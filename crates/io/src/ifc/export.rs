// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Model walls -> IFC4X3_ADD2. Walls are placed in their own frame (origin = axis start,
//! x along the axis, y to the left), so the layer-set usage direction is the local +Y.

use super::MERGED_TAG;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use ddc_geom::arc::{edge_mid, ArcAxis, BulgeRing, CHORD_SAG};
#[cfg(test)]
use ddc_geom::layered::{layer_footprints, LayerPieces};
use ddc_geom::layered::{Layer, Strip};
use ddc_geom::wall_lean::Lean;
use ddc_geom::{v2, Tol, V2};
use ddc_model::{Boundary, Model};

use super::step::{list, r, real, reals, text, Step};

mod adv;
mod classify_auto;
mod covers;
pub(super) mod cuts;
pub(super) mod comp_types;
mod elem_types;
mod library_types;
mod loads;
mod ext_walls;
mod extra;
mod family_exact;
mod foreign;
mod freeform;
mod shell_elem;
mod guids;
pub(crate) use guids::own_unlinked;
mod ifc2x3;
mod matdef;
mod mep;
mod opening_fill;
mod panel_system;
pub(crate) mod phasing;
mod post;
mod projinfo;
mod provenance;
#[cfg(test)]
mod schema_names_tests;
mod schema_guard;
mod ramps;
mod rebar;
mod roof_edge;
#[cfg(test)]
mod room_roof_tests;
pub(super) mod sink;
mod solids;
mod spline_walls;
mod stairs;
mod structure;
mod topo;
mod units;
mod userprops;
mod works;
#[cfg(test)]
mod works_tests;
#[cfg(test)]
mod scale_tests;

const NONE: &str = "$";
/// Opening body overshoots both wall faces so boolean cuts are not coplanar.
const OVERCUT: f64 = 0.05;

fn db<T>(e: rusqlite::Error) -> Result<T, String> {
    Err(format!("db: {e}"))
}

struct WallRow {
    id: i64,
    wtype: i64,
    a: V2,
    b: V2,
    base_offset: f64,
    height: f64,
    offset0: Option<f64>,
    bulge: f64,
    /// Top edge (u along the axis, height above the base); None — flat at `height`.
    top: Option<Vec<(f64, f64)>>,
    /// Top of the core layers (roof structure underside); None - as `top`.
    top_core: Option<Vec<(f64, f64)>>,
    /// Roof the top follows, and `wall.top_auto`.
    top_roof: Option<i64>,
    top_auto: i64,
    /// Bottom edge (u, rise above the base) when attached to a slab; None — flat.
    base: Option<Vec<(f64, f64)>>,
    lean: Lean,
}

struct Ctx {
    s: Step,
    origin: u32,
    dir_z: u32,
    dir_x: u32,
    /// -X direction, created on the first door that opens to the right of its wall.
    dir_nx: Option<u32>,
    /// IfcRoof by roof id: hosts of skylight openings.
    roof_ent: BTreeMap<i64, u32>,
    /// IfcMaterial by name: written once, shared by every element that names it.
    mat_ids: BTreeMap<String, u32>,
    g: guids::Guids,
    /// (`prop` table, row) -> exported product, for the property sets of `userprops`.
    prod: BTreeMap<(String, i64), u32>,
    /// GlobalId of each product of `prod`.
    prod_guid: BTreeMap<(String, i64), String>,
    /// Outline of every enclosed room written: outer ring, then holes.
    room_rings: BTreeMap<i64, Vec<Vec<(f64, f64)>>>,
    /// Component -> the opening it fills: one product, held in `prod` under `opening_fill`.
    fill_of: BTreeMap<i64, i64>,
    /// (table, row) of an isolated footing, strip footing or raft -> all its parts (`prod` keeps one), for the type object.
    elem_parts: BTreeMap<(String, i64), Vec<u32>>,
    /// Material specs by name, and the IfcMaterial written for each (one per name).
    mat_spec: BTreeMap<String, ddc_model::MaterialSpec>,
    mat_origin: BTreeMap<String, String>,
    mat_look: BTreeMap<String, ddc_model::material_look::Resolved>,
    mat_ent: BTreeMap<String, u32>,
    /// IfcSurfaceStyle of a family body by material name and colour.
    part_styles: BTreeMap<(String, u32), u32>,
    /// Material definition of every family body: IfcRepresentationMap -> IfcMaterial or a set.
    comp_finish: HashMap<u32, u32>,
    /// Sets of part materials by the names in them.
    mat_sets: BTreeMap<Vec<(String, String)>, u32>,
    /// Context of the material style representations.
    mat_ctx: u32,
    /// Quantity set entity -> the names of its quantities, and product -> its quantity sets, so
    /// the sets a file brought are not written twice beside the computed ones. Names are
    /// [`Step`]'s interned ones: a `String` per element and name weighs on a large export.
    qto_items: HashMap<u32, Box<[u32]>>,
    qto_sets_on: HashMap<u32, Vec<u32>>,
    /// Slabs written without a Length whose outline is all but a rectangle -> the sides of its box.
    near_rects: BTreeMap<(String, i64), (f64, f64)>,
    /// Slabs whose file states their thickness as `Depth`: it stays what the file calls it.
    thick_depths: HashSet<i64>,
    /// Wall or slab -> volume of the columns in it without a join: the takeoff leaves it out, the
    /// body written here does not.
    loose: BTreeMap<(&'static str, i64), f64>,
    /// Elements whose type-only sets (`IFC.TypeSets`) went on their kept type object.
    type_sets_on_type: HashSet<(String, i64)>,
    /// Class of each product entity of a model row.
    class_of: HashMap<u32, String>,
    /// Source class → elements written as a proxy instead.
    proxied: BTreeMap<String, usize>,
    /// Attributes the imported elements came with, by (table, row).
    attrs: HashMap<(String, i64), phasing::Attrs>,
}

impl Ctx {
    /// Whether a quantity set of product `ent` already holds a quantity of this written name.
    fn has_quantity(&self, ent: u32, name: &str) -> bool {
        let (Some(sets), Some(k)) = (self.qto_sets_on.get(&ent), self.s.quantity_text_id(name)) else {
            return false;
        };
        sets.iter().any(|q| self.qto_items.get(q).is_some_and(|names| names.contains(&k)))
    }

    fn point3(&mut self, x: f64, y: f64, z: f64) -> u32 {
        self.s.add("IFCCARTESIANPOINT", &[reals(&[x, y, z])])
    }
    fn point2(&mut self, x: f64, y: f64) -> u32 {
        self.s.add("IFCCARTESIANPOINT", &[reals(&[x, y])])
    }
    /// Axis and RefDirection are given together or not at all (the schema's rule); left out,
    /// they are +z and +x.
    fn axis3(&mut self, p: u32, x_dir: Option<u32>) -> u32 {
        let (z, x) = x_dir.map_or((NONE.to_string(), NONE.to_string()), |x| (r(self.dir_z), r(x)));
        self.s.add("IFCAXIS2PLACEMENT3D", &[r(p), z, x])
    }
    fn placement(&mut self, rel: Option<u32>, axis: u32) -> u32 {
        let rel = rel.map_or(NONE.to_string(), r);
        self.s.add("IFCLOCALPLACEMENT", &[rel, r(axis)])
    }
    /// Identity placement in `rel` shared by a run of elements, made on first use so a level
    /// with none of them writes no placement that nothing references.
    fn shared_origin(&mut self, slot: &mut Option<u32>, rel: u32) -> u32 {
        self.place_at(slot, rel, [0.0; 3], None)
    }
    /// Placement at `at` in `rel`, x along `x_dir`, made on first use: an element that may need
    /// it (a piece with openings) writes none when it does not.
    fn place_at(&mut self, slot: &mut Option<u32>, rel: u32, at: [f64; 3], x_dir: Option<[f64; 3]>) -> u32 {
        if let Some(p) = *slot {
            return p;
        }
        let o = self.point3(at[0], at[1], at[2]);
        let xd = x_dir.map(|d| self.s.add("IFCDIRECTION", &[reals(&d)]));
        let ax = self.axis3(o, xd);
        let p = self.placement(Some(rel), ax);
        *slot = Some(p);
        p
    }
    fn rooted(&mut self, name: &str, kind: &str, id: i64, label: &str, rest: &[String]) -> u32 {
        let g = if kind.contains('/') {
            self.g.get_part(kind, id, name)
        } else {
            self.g.get(kind, id)
        };
        let guid = g.trim_matches('\'').to_string();
        let mut a = vec![g, NONE.into(), text(label), NONE.into()];
        a.extend_from_slice(rest);
        phasing::restore_attrs(self, name, kind, id, &mut a);
        let ent = self.s.add(name, &a);
        if name == "IFCELEMENTQUANTITY" {
            let items = rest.get(1).map_or("", |x| x.trim_matches(|ch| ch == '(' || ch == ')'));
            let names = items
                .split(',')
                .filter_map(|x| x.trim().strip_prefix('#')?.parse::<u32>().ok())
                .filter_map(|q| self.s.quantity_name_id(q))
                .collect();
            self.qto_items.insert(ent, names);
        } else if name == "IFCRELDEFINESBYPROPERTIES" {
            let set = rest.get(1).and_then(|x| x.strip_prefix('#')?.parse::<u32>().ok());
            if let Some(q) = set.filter(|q| self.qto_items.contains_key(q)) {
                let owners = rest.first().map_or("", |x| x.trim_matches(|ch| ch == '(' || ch == ')'));
                for o in owners.split(',').filter_map(|x| x.trim().strip_prefix('#')?.parse::<u32>().ok()) {
                    self.qto_sets_on.entry(o).or_default().push(q);
                }
            }
        }
        let product = !name.starts_with("IFCREL")
            && !matches!(name, "IFCPROPERTYSET" | "IFCELEMENTQUANTITY");
        // grid rows are axes, the IfcGrid is per level: no 1:1 link; a form carries its own sets
        if let Some(k) = guids::ext_kind(kind).filter(|k| product && !matches!(*k, "grid" | "mass")) {
            self.class_of.insert(ent, name.to_string());
            self.prod.entry((k.to_string(), id)).or_insert(ent);
            self.prod_guid.entry((k.to_string(), id)).or_insert(guid);
        }
        ent
    }
    fn rel(&mut self, name: &str, kind: &str, id: i64, rest: &[String]) -> u32 {
        self.rooted(name, kind, id, "", rest)
    }
    /// A rooted entity under a GlobalId taken with `Guids::claim`.
    fn rooted_as(&mut self, name: &str, guid: &str, label: &str, rest: &[String]) -> u32 {
        let mut a = vec![format!("'{guid}'"), NONE.into(), text(label), NONE.into()];
        a.extend_from_slice(rest);
        self.s.add(name, &a)
    }
    /// A rooted part of the entity `parent` (see `Guids::get_child`).
    fn child(&mut self, name: &str, kind: &str, id: i64, parent: (&str, i64), label: &str, rest: &[String]) -> u32 {
        let g = self.g.get_child(kind, id, parent, name);
        let mut a = vec![g, NONE.into(), text(label), NONE.into()];
        a.extend_from_slice(rest);
        self.s.add(name, &a)
    }
}

type Quad = ([(f64, f64); 2], [(f64, f64); 2]);

/// Body footprints in the wall frame. One merged ring when every layer is a single piece;
/// otherwise one ring per layer piece (exact, from the layer priority cuts).
#[cfg(test)]
fn outlines(
    s: &Strip,
    joined: &[Vec<LayerPieces>],
    idx: usize,
) -> Result<Vec<Vec<(f64, f64)>>, String> {
    let fp =
        layer_footprints(s, &joined[idx], idx, Tol::default()).map_err(|e| format!("{e:?}"))?;
    let fp: Vec<Vec<Vec<V2>>> = fp
        .into_iter()
        .map(|l| l.into_iter().map(|p| p.outer).collect())
        .collect();
    outlines_of(s, &fp)
}

/// Like `outlines`, from ready plans of layer pieces `[layer][piece]`.
fn outlines_of(s: &Strip, fp: &[Vec<Vec<V2>>]) -> Result<Vec<Vec<(f64, f64)>>, String> {
    // any other footprint is written piece by piece: the file is never refused for one wall
    let single = fp.iter().all(|l| l.len() == 1 && l[0].len() == 4);
    let (d, n) = (s.dir(), s.normal());
    let loc = |p: V2| {
        (
            (p.x - s.a.x) * d.x + (p.y - s.a.y) * d.y,
            (p.x - s.a.x) * n.x + (p.y - s.a.y) * n.y,
        )
    };
    if !single {
        let mut out = vec![];
        for piece in fp.iter().flatten() {
            let mut ring: Vec<(f64, f64)> = piece.iter().map(|p| loc(*p)).collect();
            let area: f64 = (0..ring.len())
                .map(|i| {
                    let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
                    p.0 * q.1 - q.0 * p.1
                })
                .sum();
            if area < 0.0 {
                ring.reverse();
            }
            out.push(ring);
        }
        return Ok(out);
    }
    // per layer: lower edge [start, end], upper edge [start, end]
    let mut quads: Vec<Quad> = vec![];
    for l in fp {
        let mut q: Vec<(f64, f64)> = l[0].iter().map(|p| loc(*p)).collect();
        q.sort_by(|a, b| a.1.total_cmp(&b.1));
        let (mut lo, mut hi) = ([q[0], q[1]], [q[2], q[3]]);
        lo.sort_by(|a, b| a.0.total_cmp(&b.0));
        hi.sort_by(|a, b| a.0.total_cmp(&b.0));
        quads.push((lo, hi));
    }
    let mut ring = vec![];
    for (lo, hi) in &quads {
        ring.push(lo[1]);
        ring.push(hi[1]);
    }
    for (lo, hi) in quads.iter().rev() {
        ring.push(hi[0]);
        ring.push(lo[0]);
    }
    Ok(vec![simplify(ring)])
}

/// The piece between three or more walls in the frame of the wall that owns it.
fn joint_outline(piece: &[V2], loc: &impl Fn(V2) -> (f64, f64)) -> Option<Vec<(f64, f64)>> {
    let ccw = ddc_geom::poly::area(piece) > 0.0;
    let mut ring: Vec<(f64, f64)> = piece.iter().map(|&p| loc(p)).collect();
    if !ccw {
        ring.reverse();
    }
    let ring = simplify(ring);
    (ring.len() >= 3).then_some(ring)
}

/// Plan of an opening [u0, u1] in a wall between the faces `v0` and `v1`, in the frame of the wall:
/// past the faces, except where a joint piece of the wall stands beside one. `None` if none does.
fn beside_joint(
    pieces: &[(usize, &Vec<V2>)],
    loc: &impl Fn(V2) -> (f64, f64),
    (u0, u1): (f64, f64),
    (v0, v1): (f64, f64),
) -> Option<Vec<(f64, f64)>> {
    let side = |face: f64, out: f64| -> (bool, Vec<(f64, f64)>) {
        let strip = [v2(u0, face.min(out)), v2(u1, face.min(out)), v2(u1, face.max(out)), v2(u0, face.max(out))];
        let mut on: Vec<(f64, f64)> = vec![];
        for (_, piece) in pieces {
            let ring: Vec<V2> = piece.iter().map(|&p| loc(p)).map(|q| v2(q.0, q.1)).collect();
            let r = ddc_geom::poly::clip_convex(&ring, &strip);
            if r.len() >= 3 && ddc_geom::poly::area(&r).abs() > 1e-9 {
                on.push(r.iter().fold((f64::MAX, f64::MIN), |m, p| (m.0.min(p.x), m.1.max(p.x))));
            }
        }
        on.sort_by(|a, b| a.0.total_cmp(&b.0));
        on.dedup_by(|b, a| b.0 <= a.1 + 1e-6 && { a.1 = a.1.max(b.1); true });
        let (mut pts, mut from) = (vec![(u0, out)], false);
        for &(a, b) in &on {
            if a > u0 + 1e-6 {
                pts.extend([(a, out), (a, face)]);
            } else {
                pts[0] = (u0, face);
            }
            from = b >= u1 - 1e-6;
            if !from {
                pts.extend([(b, face), (b, out)]);
            }
        }
        pts.push((u1, if from { face } else { out }));
        (!on.is_empty(), pts)
    };
    let ((low, mut ring), (high, back)) = (side(v0, v0 - OVERCUT), side(v1, v1 + OVERCUT));
    ring.extend(back.into_iter().rev());
    (low || high).then_some(ring)
}

/// Removes repeated and collinear vertices.
fn simplify(mut ring: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
    loop {
        let n = ring.len();
        let mut drop = None;
        for i in 0..n {
            let (p, c, q) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            let cross = (c.0 - p.0) * (q.1 - c.1) - (c.1 - p.1) * (q.0 - c.0);
            if near(p, c) || cross.abs() < 1e-12 {
                drop = Some(i);
                break;
            }
        }
        match drop {
            Some(i) if n > 3 => {
                ring.remove(i);
            }
            _ => return ring,
        }
    }
}

/// Frame (jambs, head, window sill rail) and panel as boxes in the opening frame
/// (origin = bottom centre of the opening, x along the wall, y through it).
fn fill_body(c: &mut Ctx, door: bool, w: f64, h: f64, depth: f64) -> Vec<u32> {
    let fw = 0.05_f64.min(w / 4.0).min(h / 4.0);
    let pt = 0.04_f64.min(depth);
    let mut b = vec![
        (fw, depth, h, -w / 2.0 + fw / 2.0, 0.0),
        (fw, depth, h, w / 2.0 - fw / 2.0, 0.0),
        (w - 2.0 * fw, depth, fw, 0.0, h - fw),
    ];
    let (pz, ph) = if door {
        (0.0, h - fw)
    } else {
        (fw, h - 2.0 * fw)
    };
    if !door {
        b.push((w - 2.0 * fw, depth, fw, 0.0, 0.0));
    }
    b.push((w - 2.0 * fw, pt, ph, 0.0, pz));
    b.into_iter()
        .map(|(dx, dy, dz, x, z)| {
            let p2 = c.point2(0.0, 0.0);
            let pos2 = c.s.add("IFCAXIS2PLACEMENT2D", &[r(p2), s(NONE)]);
            let rect = c.s.add(
                "IFCRECTANGLEPROFILEDEF",
                &[s(".AREA."), s(NONE), r(pos2), real(dx), real(dy)],
            );
            let o = c.point3(x, 0.0, z);
            let ax = c.axis3(o, None);
            c.s.add(
                "IFCEXTRUDEDAREASOLID",
                &[r(rect), r(ax), r(c.dir_z), real(dz)],
            )
        })
        .collect()
}

fn s(x: &str) -> String {
    x.to_string()
}

/// One material layer; its category is the function somebody chose, a guessed one is not written.
fn material_layer(c: &mut Ctx, l: &ddc_model::wall_types::TypeLayer) -> u32 {
    use ddc_model::wall_types::LayerFn;
    let category = match l.function {
        LayerFn::Structure => "LoadBearing",
        LayerFn::Substrate => "Substrate",
        LayerFn::Insulation => "Insulation",
        LayerFn::Air => "Air",
        LayerFn::Membrane => "Membrane",
        LayerFn::Finish1 => "Finish",
        LayerFn::Finish2 => "Finish2",
    };
    let category = if l.guessed { s(NONE) } else { text(category) };
    let mid = c.material(&l.material);
    let args = [r(mid), real(l.thickness), s(NONE), text(&l.material), s(NONE), category, s(NONE)];
    c.s.add("IFCMATERIALLAYER", &args)
}

pub fn export_ifc(model: &Model) -> Result<String, String> {
    export_ifc_with_warnings(model).map(|(t, _)| t)
}

/// As `export_ifc`; also the GlobalId conflicts that were resolved by generating a new id.
pub fn export_ifc_with_warnings(model: &Model) -> Result<(String, Vec<String>), String> {
    export_with_guids(model).map(|(t, g)| (t, g.warnings))
}

fn export_with_guids(model: &Model) -> Result<(String, guids::Guids), String> {
    let (step, mut g) = run(model, Step::default())?;
    let lang = crate::words::model_lang(model, "en");
    g.warnings.extend(crate::ifc::weights_unit_note(model, &lang));
    let missing = sink::not_written(model, &g)?;
    g.warnings.extend(sink::cuts_not_in(model, None, &g.cuts_lost)?);
    g.warnings.extend(sink::left_out(&missing));
    let text = step.finish("model.ifc");
    // Every real written passes through here: NaN/inf must never reach a file.
    part("the file", crate::ifc::check_step(&text))?;
    Ok((text, g))
}

/// (table, row) -> GlobalIds of the entities that stand for the row.
pub(crate) type RowGuids = HashMap<(String, i64), Vec<String>>;

/// The file [`export_ifc_with`] writes without options, and which entities each row became. For
/// reading only: a part that cannot be written is left out and named in `lost`.
pub(crate) struct RowsFile {
    pub text: String,
    pub rows: RowGuids,
    pub lost: Vec<String>,
}

pub(crate) fn export_with_rows(model: &Model) -> Result<RowsFile, String> {
    let (r, lost) = parts::gather(|| {
        let opts = IfcOptions::default();
        let (d, g) = draft_with_guids(model, &opts)?;
        let rows = sink::row_guids(model, &g)?;
        Ok::<_, String>((finish_ifc_draft(d, &opts)?.0, rows))
    });
    let (text, rows) = r?;
    Ok(RowsFile { text, rows, lost })
}

/// Parts of an export that may fail alone while [`parts::gather`] listens; in a file to be saved
/// each failure still ends the export.
pub(crate) mod parts {
    use std::cell::{Cell, RefCell};

    thread_local! {
        static LOST: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
        static FAIL: Cell<Option<&'static str>> = const { Cell::new(None) };
    }

    struct Back(Option<Vec<String>>);
    impl Drop for Back {
        fn drop(&mut self) {
            LOST.with(|l| *l.borrow_mut() = self.0.take());
        }
    }

    pub(super) fn gather<R>(f: impl FnOnce() -> R) -> (R, Vec<String>) {
        let _back = Back(LOST.with(|l| l.replace(Some(vec![]))));
        let r = f();
        let lost = LOST.with(|l| l.borrow_mut().take()).unwrap_or_default();
        (r, lost)
    }

    /// Before the work of the part `name`: the failure a test asked for.
    pub(super) fn start(name: &str) -> Result<(), String> {
        match FAIL.with(Cell::get) {
            Some(n) if n == name => Err("made to fail".to_string()),
            _ => Ok(()),
        }
    }

    /// The result of the part `name`; a failure that is gathered gives an empty one.
    pub(super) fn part<T: Default>(name: &'static str, r: Result<T, String>) -> Result<T, String> {
        let e = match r {
            Ok(v) => return Ok(v),
            Err(e) if ddc_geom::cancel::requested() => return Err(e),
            Err(e) => e,
        };
        LOST.with(|l| match l.borrow_mut().as_mut() {
            Some(lost) => {
                let line = format!("{name}: {e}");
                if !lost.contains(&line) {
                    lost.push(line);
                }
                Ok(T::default())
            }
            None => Err(e),
        })
    }

    /// Makes the part `name` fail at its [`start`] on this thread until called with `None`.
    #[cfg(test)]
    pub(crate) fn fail(name: Option<&'static str>) {
        FAIL.with(|f| f.set(name));
    }
}
use parts::part;

pub use post::{IfcOptions, IfcSchema};
pub use units::LengthUnit;
pub use ext_walls::{
    explicit as wall_flag_set, try_explicit as try_wall_flag_set, try_wall_flag_in, wall_flag_in, wall_flags, wall_outward,
};

/// Export for exchange: schema from `opts` (IFC4 by default; IFC2X3 and IFC4X3 on request),
/// element types, common property sets, header time stamp. Same model and options (with a
/// fixed time stamp) give identical bytes.
pub fn export_ifc_with(
    model: &Model,
    opts: &IfcOptions,
) -> Result<(String, Vec<String>), String> {
    finish_ifc_draft(export_ifc_draft(model, opts)?, opts)
}

/// The first half of [`export_ifc_with`]: the entities, before the schema pass and the check.
/// A caller without threads (the browser) runs the halves in separate frames.
pub struct IfcDraft {
    text: String,
    warnings: Vec<String>,
    salt: String,
    /// The project's length unit, for a finish without an asked one.
    unit: Option<LengthUnit>,
    /// Types the imported elements had in their file.
    kept: post::Kept,
    /// Source entities the model has no row for, with their relations.
    foreign: Vec<crate::ifc::foreign::Unit>,
    file_qto: HashSet<String>,
    /// The file name the header carries.
    name: String,
    author: String,
    organization: String,
}

impl IfcDraft {
    /// The header names the file it is saved as, not the project.
    pub fn named(mut self, file_name: &str) -> Self {
        self.name = file_name.into();
        self
    }
}

/// Writes the model's entities; the model is not needed after this.
pub fn export_ifc_draft(model: &Model, opts: &IfcOptions) -> Result<IfcDraft, String> {
    draft_with_guids(model, opts).map(|x| x.0)
}

fn draft_with_guids(model: &Model, opts: &IfcOptions) -> Result<(IfcDraft, guids::Guids), String> {
    let ((text, mut g), note) = adv::with_options(opts, || export_with_guids(model))?;
    let mut warnings = std::mem::take(&mut g.warnings);
    warnings.extend(note);
    let unit = units::with_project_unit(opts, model).length_unit;
    let name = projinfo::file_name(model);
    let by = projinfo::with_author(model, opts);
    let draft = IfcDraft { text, warnings, salt: post::project_salt(model), unit, name, author: by.author, organization: by.organization, kept: post::kept_types(model), foreign: crate::ifc::foreign::load(model.sql()), file_qto: post::file_qto(model) };
    Ok((draft, g))
}

/// The second half: the schema pass and the file check.
pub fn finish_ifc_draft(d: IfcDraft, opts: &IfcOptions) -> Result<(String, Vec<String>), String> {
    let mut opts = IfcOptions { length_unit: opts.length_unit.or(d.unit), ..opts.clone() };
    if opts.author.is_empty() {
        opts.author = d.author;
    }
    if opts.organization.is_empty() {
        opts.organization = d.organization;
    }
    let (out, more) = post::apply_kept(&d.text, &opts, &d.name, &d.salt, &d.kept, &d.foreign, &d.file_qto)?;
    part("the file", crate::ifc::check_step(&out))?;
    let mut warnings = d.warnings;
    warnings.extend(more);
    Ok((out, warnings))
}

/// The whole model through `step`, kept in memory or streaming to a sink.
/// Times the export phase by phase (`ddc_model::perf`): `to` closes the running span, opens the next.
struct Lap(Option<ddc_model::perf::Span>);

impl Lap {
    fn to(&mut self, name: &'static str) {
        self.0 = Some(ddc_model::perf::span(name));
    }
}

/// An opening of a wall: id, along, width, sill, height, kind, swing side and hinge.
type Op = (i64, f64, f64, f64, f64, String, bool, bool);

/// Own quantity set of an element whose takeoff volume is not that of the body in the file.
pub(crate) const TAKEOFF_SET: &str = "DDC_TakeoffQuantities";

fn loose_columns(model: &Model) -> Result<BTreeMap<(&'static str, i64), f64>, String> {
    let mut out = BTreeMap::new();
    for c in model.columns_without_join().map_err(|e| e.to_string())? {
        *out.entry((c.kind, c.host)).or_insert(0.0) += c.volume;
    }
    Ok(out)
}

/// States the takeoff volume `v` of `el` beside its NetVolume, when columns without a join take
/// `loose` off it.
fn takeoff_volume(c: &mut Ctx, (kind, id): (&str, i64), el: u32, unit: u32, loose: f64, v: f64) {
    if loose <= 1e-9 {
        return;
    }
    let about = text("Volume in the takeoff: columns standing in the element are left out");
    let q = c.s.add("IFCQUANTITYVOLUME", &[text("TakeoffVolume"), about, r(unit), real(v), s(NONE)]);
    let set = c.rooted("IFCELEMENTQUANTITY", kind, id, TAKEOFF_SET, &[s(NONE), list(&[q])]);
    c.rel("IFCRELDEFINESBYPROPERTIES", &format!("{kind}-rel"), id, &[list(&[el]), r(set)]);
}

fn run(model: &Model, step: Step) -> Result<(Step, guids::Guids), String> {
    let mut lap = Lap(None);
    lap.to("ifc.checks");
    let open_rooms = open_rooms(model);
    lap.to("ifc.head");
    let sql = model.sql();
    let tol = Tol::default();
    let mut c = Ctx {
        s: step,
        origin: 0,
        dir_z: 0,
        dir_x: 0,
        dir_nx: None,
        roof_ent: BTreeMap::new(),
        mat_ids: BTreeMap::new(),
        g: guids::Guids::load(model)?,
        prod: BTreeMap::new(),
        prod_guid: BTreeMap::new(),
        room_rings: BTreeMap::new(),
        elem_parts: BTreeMap::new(),
        mat_spec: matdef::load(model)?,
        mat_origin: matdef::origins(model)?,
        mat_look: matdef::looks(model)?,
        part_styles: BTreeMap::new(),
        comp_finish: HashMap::new(),
        mat_sets: BTreeMap::new(),
        mat_ent: BTreeMap::new(),
        mat_ctx: 0,
        qto_items: HashMap::new(),
        qto_sets_on: HashMap::new(),
        near_rects: BTreeMap::new(),
        thick_depths: HashSet::new(),
        loose: loose_columns(model)?,
        type_sets_on_type: HashSet::new(),
        fill_of: BTreeMap::new(),
        class_of: HashMap::new(),
        proxied: BTreeMap::new(),
        attrs: phasing::attrs(model)?,
    };

    // --- context, units, project
    c.origin = c.point3(0.0, 0.0, 0.0);
    c.dir_z = c.s.add("IFCDIRECTION", &[reals(&[0.0, 0.0, 1.0])]);
    c.dir_x = c.s.add("IFCDIRECTION", &[reals(&[1.0, 0.0, 0.0])]);
    let world = c.axis3(c.origin, Some(c.dir_x));
    let north = topo::true_north(&mut c, model);
    let ctx = c.s.add(
        "IFCGEOMETRICREPRESENTATIONCONTEXT",
        &[s(NONE), text("Model"), s("3"), s("1.E-6"), r(world), north],
    );
    let sub = |c: &mut Ctx, id: &str, view: &str| {
        c.s.add(
            "IFCGEOMETRICREPRESENTATIONSUBCONTEXT",
            &[
                text(id),
                text("Model"),
                s("*"),
                s("*"),
                s("*"),
                s("*"),
                r(ctx),
                s(NONE),
                s(view),
                s(NONE),
            ],
        )
    };
    let body_ctx = sub(&mut c, "Body", ".MODEL_VIEW.");
    c.mat_ctx = body_ctx;
    let axis_ctx = sub(&mut c, "Axis", ".GRAPH_VIEW.");
    let unit = |c: &mut Ctx, t: &str, n: &str| c.s.add("IFCSIUNIT", &[s("*"), s(t), s(NONE), s(n)]);
    let len_u = unit(&mut c, ".LENGTHUNIT.", ".METRE.");
    let area_u = unit(&mut c, ".AREAUNIT.", ".SQUARE_METRE.");
    let vol_u = unit(&mut c, ".VOLUMEUNIT.", ".CUBIC_METRE.");
    let ang_u = unit(&mut c, ".PLANEANGLEUNIT.", ".RADIAN.");
    let mass_u = c.s.add("IFCSIUNIT", &[s("*"), s(".MASSUNIT."), s(".KILO."), s(".GRAM.")]);
    let mut unit_list = vec![len_u, area_u, vol_u, ang_u, mass_u];
    unit_list.extend(loads::units(&mut c, model, len_u)?);
    let units = c.s.add("IFCUNITASSIGNMENT", &[list(&unit_list)]);
    let q_units = [len_u, area_u, vol_u];
    topo::map_conversion(&mut c, model, ctx, len_u);
    let info = projinfo::load(model)?;
    let [obj_type, long_name, phase] = projinfo::head(&info);
    let project = c.rooted(
        "IFCPROJECT",
        "project",
        0,
        projinfo::name(&info),
        &[obj_type, long_name, phase, list(&[ctx]), r(units)],
    );
    projinfo::pset(&mut c, project, &info, &crate::site::web::export_credit(model));
    projinfo::review_pset(&mut c, project, model);
    let addr = projinfo::address(&mut c, &info);

    // --- site, building
    let ax = c.axis3(c.origin, None);
    let site_pl = c.placement(None, ax);
    let [lat, lon, ref_z] = topo::site_attrs(model);
    let site = c.rooted(
        "IFCSITE",
        "site",
        0,
        &topo::site_name(model),
        &[
            s(NONE),
            r(site_pl),
            s(NONE),
            s(NONE),
            s(".ELEMENT."),
            lat,
            lon,
            ref_z,
            s(NONE),
            addr.clone(),
        ],
    );
    let ax = c.axis3(c.origin, None);
    let bld_pl = c.placement(Some(site_pl), ax);
    let building = c.rooted(
        "IFCBUILDING",
        "building",
        0,
        "Building",
        &[
            s(NONE),
            r(bld_pl),
            s(NONE),
            s(NONE),
            s(".ELEMENT."),
            s(NONE),
            s(NONE),
            addr,
        ],
    );
    c.rel(
        "IFCRELAGGREGATES",
        "agg-project",
        0,
        &[r(project), list(&[site])],
    );
    c.rel(
        "IFCRELAGGREGATES",
        "agg-site",
        0,
        &[r(site), list(&[building])],
    );
    topo::survey_pset(&mut c, model, site);
    for w in topo::site_elements(&mut c, model, site, site_pl, body_ctx, q_units)? {
        eprintln!("ifc export: {w}");
    }

    lap.to("ifc.types");
    // --- materials and layer sets
    let mut layer_sets: BTreeMap<i64, (u32, f64)> = BTreeMap::new();
    let types: Vec<(i64, String)> = {
        let mut st = sql
            .prepare("SELECT id,name FROM wall_type ORDER BY id")
            .or_else(db)?;
        let rows = st
            .query_map([], |x| Ok((x.get(0)?, x.get(1)?)))
            .or_else(db)?;
        rows.collect::<Result<_, _>>().or_else(db)?
    };
    for (tid, tname) in &types {
        let layers = model.wall_type_layers_full(*tid).map_err(|e| e.to_string())?;
        let ids: Vec<u32> = layers.iter().map(|l| material_layer(&mut c, l)).collect();
        let set =
            c.s.add("IFCMATERIALLAYERSET", &[list(&ids), text(tname), s(NONE)]);
        layer_sets.insert(*tid, (set, layers.iter().map(|l| l.thickness).sum()));
    }

    // --- slab layer sets (layer 0 is the top; usage runs downward from the top face)
    let mut slab_sets: BTreeMap<i64, (u32, f64)> = BTreeMap::new();
    let stypes: Vec<(i64, String)> = {
        let mut st = sql
            .prepare("SELECT id,name FROM slab_type ORDER BY id")
            .or_else(db)?;
        let rows = st
            .query_map([], |x| Ok((x.get(0)?, x.get(1)?)))
            .or_else(db)?;
        rows.collect::<Result<_, _>>().or_else(db)?
    };
    for (tid, tname) in &stypes {
        let layers = model.slab_type_layers_full(*tid).map_err(|e| e.to_string())?;
        let ids: Vec<u32> = layers.iter().map(|l| material_layer(&mut c, l)).collect();
        let set =
            c.s.add("IFCMATERIALLAYERSET", &[list(&ids), text(tname), s(NONE)]);
        slab_sets.insert(*tid, (set, layers.iter().map(|l| l.thickness).sum()));
    }
    let dir_down = c.s.add("IFCDIRECTION", &[reals(&[0.0, 0.0, -1.0])]);

    // --- storeys and walls
    let levels: Vec<(i64, String, f64)> = {
        let mut st = sql
            .prepare("SELECT id,name,elevation FROM level ORDER BY id")
            .or_else(db)?;
        let rows = st
            .query_map([], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)))
            .or_else(db)?;
        rows.collect::<Result<_, _>>().or_else(db)?
    };
    let mut storeys = vec![];
    let mut storey_pls = vec![];
    let mut storey_walls: Vec<(u32, Vec<u32>)> = vec![];
    let mut storey_spaces: Vec<(u32, Vec<u32>)> = vec![];
    let mut room_spaces: BTreeMap<i64, u32> = BTreeMap::new();
    let mut wall_ent: BTreeMap<i64, u32> = BTreeMap::new();
    let mut wall_ext: BTreeMap<i64, bool> = BTreeMap::new();
    let mut comp_maps: BTreeMap<(i64, String), u32> = BTreeMap::new();
    let mut comp_type_out: BTreeMap<i64, comp_types::Members> = BTreeMap::new();
    let mut waiting = opening_fill::Waiting::load(model)?;
    let mut solid_voids: Vec<solids::PendingVoid> = vec![];
    let mut solid_asm = solids::Assemblies::default();
    let mut mass_joins = None;
    let net = model.mep_network(None).map_err(|e| e.to_string())?;
    let extra = extra::prepare(model)?;
    lap.to("ifc.cuts");
    let cut = cuts::plan(model)?;
    let struct_bodies = structure::load(model)?;
    let mut mep_out = mep::MepOut {
        devices: mep::device_ports(model, &net)?,
        ..Default::default()
    };
    // the wall regions of every level (exterior flags)
    lap.to("ifc.arrange");
    let regions_of: BTreeMap<i64, Vec<_>> = {
        let ids: Vec<i64> = levels.iter().map(|l| l.0).collect();
        let all = model.wall_regions_many(&ids).unwrap_or_default();
        ids.into_iter().zip(all).collect()
    };
    let any_roof: bool = sql.query_row("SELECT EXISTS(SELECT 1 FROM roof)", [], |x| x.get(0)).or_else(db)?;
    let faces = model.wall_face_areas().map_err(|e| e.to_string())?;
    let built_gross = model.built_wall_gross().map_err(|e| e.to_string())?;
    let shaped_areas = model.shaped_opening_areas().map_err(|e| e.to_string())?;
    for (lid, lname, elev) in &levels {
        lap.to("ifc.lvl.head");
        c.s.alive()?;
        let p = c.point3(0.0, 0.0, *elev);
        let ax = c.axis3(p, None);
        let pl = c.placement(Some(bld_pl), ax);
        storey_pls.push(pl);
        let storey = c.rooted(
            "IFCBUILDINGSTOREY",
            "storey",
            *lid,
            lname,
            &[
                s(NONE),
                r(pl),
                s(NONE),
                s(NONE),
                s(".ELEMENT."),
                real(*elev),
            ],
        );
        storeys.push(storey);

        lap.to("ifc.w.rows");
        let walls: Vec<WallRow> = {
            let mut st = sql
                .prepare(
                    "SELECT id,wtype,ax,ay,bx,by,base_offset,height,offset0,bulge,top_profile,lean,top_scale,top_core,top_roof,top_auto \
                     FROM wall WHERE level=?1 ORDER BY id",
                )
                .or_else(db)?;
            let rows = st
                .query_map([lid], |x| {
                    Ok(WallRow {
                        id: x.get(0)?,
                        wtype: x.get(1)?,
                        a: v2(x.get(2)?, x.get(3)?),
                        b: v2(x.get(4)?, x.get(5)?),
                        base_offset: x.get(6)?,
                        height: x.get(7)?,
                        offset0: x.get(8)?,
                        bulge: x.get(9)?,
                        top: x
                            .get::<_, Option<String>>(10)?
                            .as_deref()
                            .and_then(ddc_model::parse_top_profile),
                        top_core: x
                            .get::<_, Option<String>>(13)?
                            .as_deref()
                            .and_then(ddc_model::parse_top_profile),
                        top_roof: x.get(14)?,
                        top_auto: x.get::<_, Option<i64>>(15)?.unwrap_or(0),
                        base: None,
                        lean: Lean::new(x.get(11)?, x.get(12)?),
                    })
                })
                .or_else(db)?;
            let mut v: Vec<WallRow> = rows.collect::<Result<_, _>>().or_else(db)?;
            let straight: Vec<i64> = v.iter().filter(|w| w.bulge == 0.0).map(|w| w.id).collect();
            let bases = model.wall_base_profiles(&straight).map_err(|e| e.to_string())?;
            for (w, base) in v.iter_mut().filter(|w| w.bulge == 0.0).zip(bases) {
                w.base = base;
            }
            v
        };
        lap.to("ifc.w.ext");
        {
            let regions = regions_of.get(lid).map(Vec::as_slice).unwrap_or_default();
            let mut geoms = vec![];
            for w in &walls {
                let (_, total) = layer_sets.get(&w.wtype).ok_or("wall type missing")?;
                let o0 = w.offset0.unwrap_or(-total / 2.0);
                geoms.push((w.id, w.a, w.b, w.bulge, o0, *total));
            }
            wall_ext.extend(ext_walls::resolve(model, regions, &geoms));
        }
        lap.to("ifc.w.strips");
        let mut strips = vec![];
        // layers of each wall type: read once, not once per wall
        let mut type_layers: BTreeMap<i64, (Vec<f64>, Vec<(bool, u8)>)> = BTreeMap::new();
        for w in &walls {
            let (_, total) = layer_sets.get(&w.wtype).ok_or("wall type missing")?;
            if !type_layers.contains_key(&w.wtype) {
                let mut st = sql
                    .prepare("SELECT thickness FROM wall_type_layer WHERE wtype=?1 ORDER BY pos")
                    .or_else(db)?;
                let rows = st.query_map([w.wtype], |x| x.get(0)).or_else(db)?;
                let th: Vec<f64> = rows.collect::<Result<_, _>>().or_else(db)?;
                let fl = model.wall_layer_flags(w.wtype).unwrap_or_default();
                type_layers.insert(w.wtype, (th, fl));
            }
            let (th, fl) = &type_layers[&w.wtype];
            strips.push(Strip {
                a: w.a,
                b: w.b,
                layers: {
                    th.iter()
                        .enumerate()
                        .map(|(k, t)| {
                            Layer::with_priority(
                                *t,
                                fl.get(k).map_or(Layer::DEFAULT_PRIORITY, |f| f.1),
                            )
                        })
                        .collect()
                },
                offset0: w.offset0.unwrap_or(-total / 2.0),
                base: elev + w.base_offset,
                height: w.height,
            });
        }
        // a wall with no outline even alone stops nothing and crosses nothing: left out, by name
        let (walls, strips): (Vec<WallRow>, Vec<Strip>) = walls
            .into_iter()
            .zip(strips)
            .filter(|(w, st)| {
                let alone = ddc_model::join_tolerant(std::slice::from_ref(st), &[w.bulge], &[], tol);
                let drawn = alone.is_ok_and(|j| j.0.rings.iter().all(|r| !r.is_empty()));
                if !drawn {
                    c.g.warnings.push(format!("wall {}: its outline cannot be built, left out of the IFC file", w.id));
                }
                drawn
            })
            .unzip();
        lap.to("ifc.w.join");
        let bulges: Vec<f64> = walls.iter().map(|w| w.bulge).collect();
        // an edited model may hold overlapping corners: those walls get butt ends, as in the model
        let ids: Vec<i64> = walls.iter().map(|w| w.id).collect();
        let prefs = model.join_prefs(&ids).map_err(|e| e.to_string())?;
        let (joined, left_out) = ddc_model::join_tolerant(&strips, &bulges, &prefs, tol)
            .map_err(|e| format!("{e:?}"))?;
        for &(a, b) in &left_out {
            c.g.warnings.push(if a == b {
                format!("wall {}: its joint cannot be built, written with square ends", walls[a].id)
            } else {
                format!("walls {} and {}: not joined with each other, written with a square end", walls[a].id, walls[b].id)
            });
        }
        let mut crossed = model.crossing_cuts(&ids, &strips, &bulges, &joined, &left_out).map_err(|e| e.to_string())?;
        // a door that reaches past a corner or a T opens the neighbour's body too
        let past = model.past_hole_cuts(&ids, &strips, &bulges, &joined, &left_out).map_err(|e| e.to_string())?;
        crossed.iter_mut().zip(past).for_each(|(c, p)| c.extend(p));
        // lean holds on walls with a flat top, straight or arc, and on straight ones under a roof (as in the model)
        let mut leans: Vec<Lean> = walls
            .iter()
            .map(|w| {
                let ok = (w.top.is_none() || (w.top_auto == 1 && w.bulge == 0.0)) && w.lean.valid();
                if ok { w.lean } else { Lean::PLAIN }
            })
            .collect();
        let (mut tall, mut lean_tops) = (strips.clone(), vec![vec![]; strips.len()]);
        let top_join = if leans.iter().any(|l| !l.is_plain()) {
            for (i, w) in walls.iter().enumerate().filter(|(_, w)| w.top.is_some()) {
                if leans[i].is_plain() {
                    continue;
                }
                let core = if w.top_core.is_some() { model.wall_core_layers(w.wtype).map_err(|e| e.to_string())? } else { vec![] };
                let line = |k: usize| w.top_core.as_ref().filter(|_| core.get(k) == Some(&true)).or(w.top.as_ref()).cloned().unwrap_or_default();
                lean_tops[i] = (0..strips[i].layers.len()).map(line).collect();
            }
            ddc_geom::wall_lean::raise(&mut tall, &mut leans, &lean_tops);
            let (tops, top_b) = ddc_geom::wall_lean::top_strips(&tall, &bulges, &leans);
            ddc_model::join_tolerant(&tops, &top_b, &prefs, tol).ok().map(|j| j.0)
        } else {
            None
        };
        // spline walls of the level: the arc pieces of each export as one IfcWall
        let splines: BTreeMap<i64, ddc_model::SplineWallSpec> = model
            .spline_walls(Some(*lid))
            .map_err(|e| e.to_string())?
            .into_iter()
            .collect();
        let mut spline_of: BTreeMap<i64, i64> = BTreeMap::new();
        for sid in splines.keys() {
            for p in model.spline_wall_pieces(*sid).map_err(|e| e.to_string())? {
                spline_of.insert(p, *sid);
            }
        }
        lap.to("ifc.w.loop");
        // quantities, openings and shaped openings of the level's walls: one query each, not one per wall
        let wall_qty: BTreeMap<i64, (f64, f64)> = {
            let mut st = sql
                .prepare(
                    "SELECT q.wall, COALESCE(SUM(q.volume),0), COALESCE(SUM(q.plan_area),0) \
                     FROM wall_qty q JOIN wall w ON w.id=q.wall WHERE w.level=?1 GROUP BY q.wall",
                )
                .or_else(db)?;
            let rows = st.query_map([lid], |x| Ok((x.get(0)?, (x.get(1)?, x.get(2)?)))).or_else(db)?;
            rows.collect::<Result<_, _>>().or_else(db)?
        };
        let mut ops_of: BTreeMap<i64, Vec<Op>> = BTreeMap::new();
        {
            let mut st = sql
                .prepare(
                    "SELECT o.wall,o.id,o.along,o.width,o.sill,o.height,o.kind,o.swing_side,o.swing_hinge FROM opening o \
                     JOIN wall w ON w.id=o.wall WHERE w.level=?1 ORDER BY o.id",
                )
                .or_else(db)?;
            let rows = st
                .query_map([lid], |x| {
                    Ok((x.get::<_, i64>(0)?, (x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?, x.get(5)?, x.get(6)?, x.get(7)?, x.get(8)?)))
                })
                .or_else(db)?;
            for r in rows {
                let (wall, op) = r.or_else(db)?;
                ops_of.entry(wall).or_default().push(op);
            }
        }
        let shaped_walls: std::collections::BTreeSet<i64> = {
            let mut st = sql
                .prepare(
                    "SELECT DISTINCT o.wall FROM opening_shape s JOIN opening o ON o.id=s.opening \
                     JOIN wall w ON w.id=o.wall WHERE w.level=?1",
                )
                .or_else(db)?;
            let rows = st.query_map([lid], |x| x.get(0)).or_else(db)?;
            rows.collect::<Result<_, _>>().or_else(db)?
        };
        // openings with a place of their own in the wall: the rule and the offset of the frame
        let mut placed: BTreeMap<i64, (String, f64)> = BTreeMap::new();
        {
            let mut st = sql
                .prepare(
                    "SELECT o.id, o.reveal, c.y FROM opening o JOIN opening_comp l ON l.opening=o.id \
                     JOIN comp c ON c.id=l.comp JOIN wall w ON w.id=o.wall WHERE o.reveal IS NOT NULL AND w.level=?1",
                )
                .or_else(db)?;
            let rows = st.query_map([lid], |x| Ok((x.get(0)?, (x.get(1)?, x.get(2)?)))).or_else(db)?;
            for r in rows {
                let (id, v) = r.or_else(db)?;
                placed.insert(id, v);
            }
        }
        let rebated: BTreeMap<i64, ddc_model::RevealBoxes> = if placed.is_empty() {
            BTreeMap::new()
        } else {
            model.level_reveal_boxes(*lid).map_err(|e| e.to_string())?.into_iter().map(|b| (b.1, b.2)).collect()
        };
        // the pieces between three or more walls, each with the layer it belongs to
        let mut joints: Vec<Vec<(usize, &Vec<V2>)>> = vec![vec![]; walls.len()];
        for (ring, o) in joined.fillers.iter().zip(&joined.filler_owners) {
            joints[o.0].push((o.1, ring));
        }
        let mut spline_ent: BTreeMap<i64, u32> = BTreeMap::new();
        let mut elems = vec![];
        for (i, w) in walls.iter().enumerate() {
            let st = &strips[i];
            let lean = leans[i];
            let leaning = !lean.is_plain();
            let (set, total) = layer_sets[&w.wtype];
            let d = st.dir();
            let arc = (w.bulge != 0.0)
                .then(|| ArcAxis::new(w.a, w.b, w.bulge, tol))
                .transpose()
                .map_err(|e| format!("wall {}: arc {e:?}", w.id))?;
            let length = arc.map_or(st.length(), |a| a.length());
            let off0 = st.offset0;
            // wall frame: origin a, x along the chord, y to its left
            let n = st.normal();
            let loc = |p: V2| ((p - w.a).dot(d), (p - w.a).dot(n));

            // placement in the storey frame
            let mut wpl_slot = None;
            let (w_at, w_x) = ([w.a.x, w.a.y, w.base_offset], Some([d.x, d.y, 0.0]));
            let mut wpl_of = |c: &mut Ctx| c.place_at(&mut wpl_slot, pl, w_at, w_x);
            // a spline wall's piece: the IfcWall of the whole wall (written at its first piece)
            // stands in for the piece's own; the piece frame still places its openings
            let group = match spline_of.get(&w.id) {
                Some(&sid) => Some(match spline_ent.get(&sid) {
                    Some(&e) => e,
                    None => {
                        let host = spline_walls::Host {
                            wpl: wpl_of(&mut c),
                            loc: &loc,
                            body_ctx,
                            axis_ctx,
                            set: (set, total),
                            units: q_units,
                        };
                        let th = &type_layers[&w.wtype].0;
                        let e = spline_walls::wall(&mut c, model, sid, &splines[&sid], th, &host)?;
                        spline_ent.insert(sid, e);
                        elems.push(e);
                        e
                    }
                }),
                None => None,
            };

            lap.to("ifc.w.body");
            // body
            let mut solids = vec![];
            // core layers under a roof with a finish below its structure: own outlines and own clip
            let split = w.top_core.is_some() && arc.is_none() && !leaning && group.is_none();
            let mut core_curves: Vec<u32> = vec![];
            // a wall another one runs through: every layer by itself, less what it gives up
            let cuts = &crossed[i];
            let mut layer_curves: Vec<(u32, bool, usize, Vec<V2>)> = vec![];
            // an arc wall's profile (u along the axis): faceted sectors, each with its own clip
            let arc_top = arc.filter(|_| !leaning && group.is_none()).and(w.top.as_ref());
            // niches and holes of the drawn outline
            let (voids, alone) = if arc.is_none() && group.is_none() {
                model.wall_voids(w.id).map_err(|e| format!("wall {}: {e}", w.id))?
            } else {
                Default::default()
            };
            // square-ended layers and nothing else shaping them: each is the outline itself,
            // extruded across its thickness; (y0, y1) per layer
            let across: Option<Vec<(f64, f64)>> = (alone && !leaning && !split && cuts.is_empty() && joints[i].is_empty())
                .then(|| {
                    joined.rings[i]
                        .iter()
                        .map(|layer| {
                            let [ring] = &layer[..] else { return None };
                            let q: Vec<(f64, f64)> = ring.tessellate(CHORD_SAG).iter().map(|&p| loc(p)).collect();
                            let (y0, y1) = q.iter().fold((f64::MAX, f64::MIN), |m, p| (m.0.min(p.1), m.1.max(p.1)));
                            let square = q.len() == 4
                                && q.iter().all(|p| {
                                    (p.0.abs() < 1e-6 || (p.0 - length).abs() < 1e-6)
                                        && ((p.1 - y0).abs() < 1e-6 || (p.1 - y1).abs() < 1e-6)
                                });
                            square.then_some((y0, y1))
                        })
                        .collect::<Option<Vec<_>>>()
                })
                .flatten();
            let round_end = arc.is_none() && joined.rings[i].iter().flatten().any(|r| r.bulges.iter().any(|b| *b != 0.0));
            let curves: Vec<u32> = if leaning || group.is_some() || arc_top.is_some() || across.is_some() {
                vec![]
            } else if !cuts.is_empty() {
                let core = if split { model.wall_core_layers(w.wtype).unwrap_or_default() } else { vec![] };
                for (l, rings) in joined.rings[i].iter().enumerate() {
                    let is_core = core.get(l) == Some(&true);
                    let own = joints[i].iter().filter(|j| j.0 == l);
                    let own: Vec<BulgeRing> = own.map(|j| BulgeRing::from_polygon(j.1.clone())).collect();
                    for ring in rings.iter().chain(&own) {
                        let flat = ring.tessellate(CHORD_SAG);
                        if arc.is_some() {
                            // the arcs stay exact, the prisms are taken out of the body
                            layer_curves.push((indexed_curve(&mut c, ring, &loc), is_core, l, flat));
                            continue;
                        }
                        for mut part in ddc_geom::crossing::outline_through(&flat, l, cuts) {
                            if ddc_geom::poly::area(&part) < 0.0 {
                                part.reverse();
                            }
                            let curve = local_polyline(&mut c, &part, &loc);
                            layer_curves.push((curve, is_core, l, part));
                        }
                    }
                }
                vec![]
            } else if arc.is_some() || round_end {
                let core = if split { model.wall_core_layers(w.wtype).unwrap_or_default() } else { vec![] };
                let mut out = vec![];
                for (k, layer) in joined.rings[i].iter().enumerate() {
                    for ring in layer {
                        let curve = indexed_curve(&mut c, ring, &loc);
                        if core.get(k) == Some(&true) {
                            core_curves.push(curve);
                        } else {
                            out.push(curve);
                        }
                    }
                    for (_, piece) in joints[i].iter().filter(|j| j.0 == k) {
                        let Some(ring) = joint_outline(piece, &loc) else { continue };
                        let mut pts: Vec<u32> = ring.iter().map(|q| c.point2(q.0, q.1)).collect();
                        pts.push(pts[0]);
                        let curve = c.s.add("IFCPOLYLINE", &[list(&pts)]);
                        if core.get(k) == Some(&true) {
                            core_curves.push(curve);
                        } else {
                            out.push(curve);
                        }
                    }
                }
                out
            } else if split {
                let core = model.wall_core_layers(w.wtype).unwrap_or_default();
                let mut out = vec![];
                for (k, layer) in joined.rings[i].iter().enumerate() {
                    let fp: Vec<Vec<Vec<V2>>> =
                        vec![layer.iter().map(|r| r.tessellate(CHORD_SAG)).collect()];
                    let mut rings = outlines_of(st, &fp)?;
                    for (_, piece) in joints[i].iter().filter(|j| j.0 == k) {
                        rings.extend(joint_outline(piece, &loc));
                    }
                    for ring in rings {
                        let mut pts: Vec<u32> = ring.iter().map(|q| c.point2(q.0, q.1)).collect();
                        pts.push(pts[0]);
                        let curve = c.s.add("IFCPOLYLINE", &[list(&pts)]);
                        if core.get(k) == Some(&true) {
                            core_curves.push(curve);
                        } else {
                            out.push(curve);
                        }
                    }
                }
                out
            } else {
                let fp: Vec<Vec<Vec<V2>>> = joined.rings[i]
                    .iter()
                    .map(|l| l.iter().map(|r| r.tessellate(CHORD_SAG)).collect())
                    .collect();
                let mut out = vec![];
                let mut rings = outlines_of(st, &fp)?;
                rings.extend(joints[i].iter().flat_map(|j| joint_outline(j.1, &loc)));
                for ring in rings {
                    let mut pts: Vec<u32> = ring.iter().map(|q| c.point2(q.0, q.1)).collect();
                    pts.push(pts[0]);
                    out.push(c.s.add("IFCPOLYLINE", &[list(&pts)]));
                }
                out
            };
            // a non-flat top: plan extrusion up to the highest point, intersected with the wall's
            // elevation (top edge) extruded across the wall
            let top = w.top.as_ref().filter(|_| arc.is_none());
            let base = w.base.as_ref().filter(|_| arc.is_none() && !leaning);
            let rise = top.map_or(w.height, |t| t.iter().fold(w.height, |m, p| m.max(p.1)));
            let lo = base.map_or(0.0, |b| b.iter().fold(0.0f64, |m, p| m.min(p.1)));
            let flat = vec![(0.0, w.height), (length, w.height)];
            let clip = (!leaning && across.is_none() && (top.is_some() || base.is_some())).then(|| {
                let t = top.unwrap_or(&flat);
                let b = base.map_or(&[][..], |b| &b[..]);
                elevation_solid(&mut c, t, b, length, off0.abs() + total + 1.0, (0.0, 0.0), 0.0)
            });
            let clip_core = w.top_core.as_ref().filter(|_| split).map(|t| {
                let b = base.map_or(&[][..], |b| &b[..]);
                elevation_solid(&mut c, t, b, length, off0.abs() + total + 1.0, (0.0, 0.0), 0.0)
            });
            let rise_core = w
                .top_core
                .as_ref()
                .filter(|_| split)
                .map_or(rise, |t| t.iter().fold(rise, |m, p| m.max(p.1)));
            let all: Vec<(u32, bool, usize, Vec<V2>)> = curves
                .into_iter()
                .map(|p| (p, false, 0, vec![]))
                .chain(core_curves.into_iter().map(|p| (p, true, 0, vec![])))
                .chain(layer_curves)
                .collect();
            let mut carved = vec![];
            for (poly, is_core, layer, plan) in all {
                let (clip, rise) = if is_core { (clip_core, rise_core) } else { (clip, rise) };
                let prof = c.s.add(
                    "IFCARBITRARYCLOSEDPROFILEDEF",
                    &[s(".AREA."), s(NONE), r(poly)],
                );
                let o3 = c.point3(0.0, 0.0, lo);
                let sax = c.axis3(o3, None);
                let sol = c.s.add(
                    "IFCEXTRUDEDAREASOLID",
                    &[r(prof), r(sax), r(c.dir_z), real(rise - lo)],
                );
                let body = match clip {
                    Some(e) => {
                        c.s.add("IFCBOOLEANRESULT", &[s(".INTERSECTION."), r(sol), r(e)])
                    }
                    None => sol,
                };
                // straight layers have lost what goes through their whole height in plan
                let left = cuts.iter().filter(|x| x.layer == layer && (arc.is_some() || !x.is_through()));
                let less = carve(&mut c, body, &plan, left, st.base, w.a, (d, n));
                if less != body {
                    carved.push(solids.len());
                }
                solids.push(less);
            }
            if let (Some(ax), Some(t)) = (arc, arc_top) {
                // from end to end of the body, as its volume: a corner joint carries it past the axis
                let (lo, hi) = joined.rings[i]
                    .iter()
                    .flatten()
                    .flat_map(|ring| ring.tessellate(CHORD_SAG))
                    .map(|q| ax.param_of(q))
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), u| (l.min(u), h.max(u)));
                let mut us = if lo < hi { vec![lo, hi] } else { vec![] };
                us.extend(t.iter().map(|q| q.0).filter(|u| *u > lo + 1e-9 && *u < hi - 1e-9));
                us.sort_by(f64::total_cmp);
                us.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
                let step = (10f64.to_radians() * ax.radius).max(1e-3);
                let half = off0.abs() + total + 1.0;
                for pair in us.windows(2) {
                    let parts = ((pair[1] - pair[0]) / step).ceil().max(1.0) as usize;
                    for k in 0..parts {
                        let s0 = pair[0] + (pair[1] - pair[0]) * k as f64 / parts as f64;
                        let s1 = pair[0] + (pair[1] - pair[0]) * (k + 1) as f64 / parts as f64;
                        let (p0, p1) = (ax.point_at(s0), ax.point_at(s1));
                        let ch = (p1 - p0).len();
                        if ch < 1e-9 {
                            continue;
                        }
                        let (h0, h1) = (
                            ddc_geom::top::height_at(t, s0 + 1e-7),
                            ddc_geom::top::height_at(t, s1 - 1e-7),
                        );
                        // the sector's frame: x along its chord, in the wall frame
                        let e = p1 - p0;
                        let theta = e.dot(n).atan2(e.dot(d));
                        let clip = elevation_solid(&mut c, &[(0.0, h0), (ch, h1)], &[], ch, half, loc(p0), theta);
                        let rise = w.height.max(h0).max(h1);
                        for (l, layer) in joined.rings[i].iter().enumerate() {
                            for pr in layer {
                                let mut ring = pr.tessellate(CHORD_SAG);
                                if s0 > lo + 1e-9 {
                                    ring = clip_half(&ring, ax.center, ax.tangent_at(s0));
                                }
                                if s1 < hi - 1e-9 {
                                    ring = clip_half(&ring, ax.center, ax.tangent_at(s1) * -1.0);
                                }
                                if ring.len() < 3 {
                                    continue;
                                }
                                let mut pts: Vec<u32> = ring
                                    .iter()
                                    .map(|q| {
                                        let l = loc(*q);
                                        c.point2(l.0, l.1)
                                    })
                                    .collect();
                                pts.push(pts[0]);
                                let poly = c.s.add("IFCPOLYLINE", &[list(&pts)]);
                                let prof = c.s.add(
                                    "IFCARBITRARYCLOSEDPROFILEDEF",
                                    &[s(".AREA."), s(NONE), r(poly)],
                                );
                                let o3 = c.point3(0.0, 0.0, 0.0);
                                let sax = c.axis3(o3, None);
                                let sol = c.s.add(
                                    "IFCEXTRUDEDAREASOLID",
                                    &[r(prof), r(sax), r(c.dir_z), real(rise)],
                                );
                                let body = c.s.add("IFCBOOLEANRESULT", &[s(".INTERSECTION."), r(sol), r(clip)]);
                                let mine = cuts.iter().filter(|x| x.layer == l);
                                solids.push(carve(&mut c, body, &ring, mine, st.base, w.a, (d, n)));
                            }
                        }
                    }
                }
            }
            let mut lean_measure = None;
            let mut kind = if leaning {
                let top = top_join.as_ref().map(|t| &t.rings[i]);
                let rings = &joined.rings[i];
                lean_body(&mut c, (&tall[i], w.bulge), &lean, rings, (top, &lean_tops[i]), &loc, (&mut solids, &mut lean_measure))
            } else if clip.is_none() && !carved.is_empty() && carved.len() < solids.len() {
                // whole layers beside cut ones: all of them as solids, so that one type names the body
                for &k in &carved {
                    solids[k] = c.s.add("IFCCSGSOLID", &[r(solids[k])]);
                }
                "SolidModel"
            } else if clip.is_some() || arc_top.is_some() || !carved.is_empty() {
                "CSG"
            } else {
                "SweptSolid"
            };
            if let Some(across) = across {
                if let Some(p) = model.wall_profile(w.id).map_err(|e| format!("wall {}: {e}", w.id))? {
                    solids = across
                        .iter()
                        .map(|&(y0, y1)| elevation_prism(&mut c, &p.outer, &p.holes, y0, y1))
                        .collect();
                    kind = "SweptSolid";
                }
            } else if !voids.is_empty() && !solids.is_empty() {
                // joints, roofs and the like: the body as built, less each niche and hole
                for ring in &voids {
                    let prism = elevation_prism(&mut c, ring, &[], -10.0, 10.0);
                    for body in &mut solids {
                        *body = c.s.add("IFCBOOLEANRESULT", &[s(".DIFFERENCE."), r(*body), r(prism)]);
                    }
                }
                kind = "CSG";
            }
            let wall = match group {
                Some(g) => g,
                None => {
                    // a wall wholly inside the one it crosses has no body of its own
                    let body = (!solids.is_empty()).then(|| {
                        c.s.add("IFCSHAPEREPRESENTATION", &[r(body_ctx), text("Body"), text(kind), list(&solids)])
                    });
                    // axis
                    let line = match arc {
                        Some(ax) => {
                            let (cx, cy) = loc(ax.center);
                            let cp = c.point2(cx, cy);
                            let cpl = c.s.add("IFCAXIS2PLACEMENT2D", &[r(cp), s(NONE)]);
                            let circle = c.s.add("IFCCIRCLE", &[r(cpl), real(ax.radius)]);
                            let (bx, by) = loc(w.b);
                            let (p0, p1) = (c.point2(0.0, 0.0), c.point2(bx, by));
                            let sense = if ax.sweep > 0.0 { ".T." } else { ".F." };
                            c.s.add(
                                "IFCTRIMMEDCURVE",
                                &[
                                    r(circle),
                                    list(&[p0]),
                                    list(&[p1]),
                                    s(sense),
                                    s(".CARTESIAN."),
                                ],
                            )
                        }
                        None => {
                            let (p0, p1) = (c.point2(0.0, 0.0), c.point2(length, 0.0));
                            c.s.add("IFCPOLYLINE", &[list(&[p0, p1])])
                        }
                    };
                    let axis = c.s.add(
                        "IFCSHAPEREPRESENTATION",
                        &[r(axis_ctx), text("Axis"), text("Curve2D"), list(&[line])],
                    );
                    let pds = c.s.add(
                        "IFCPRODUCTDEFINITIONSHAPE",
                        &[s(NONE), s(NONE), list(&std::iter::once(axis).chain(body).collect::<Vec<_>>())],
                    );
                    let wpl = wpl_of(&mut c);
                    let wall = c.rooted(
                        "IFCWALL",
                        "wall",
                        w.id,
                        &format!("Wall {}", w.id),
                        &[s(NONE), r(wpl), r(pds), s(NONE), s(".STANDARD.")],
                    );
                    let usage = c.s.add(
                        "IFCMATERIALLAYERSETUSAGE",
                        &[r(set), s(".AXIS2."), s(".POSITIVE."), real(off0), s(NONE)],
                    );
                    c.rel(
                        "IFCRELASSOCIATESMATERIAL",
                        "mat",
                        w.id,
                        &[list(&[wall]), r(usage)],
                    );
                    wall
                }
            };

            lap.to("ifc.w.open");
            // openings
            let ops: Vec<Op> = ops_of.remove(&w.id).unwrap_or_default();
            let mut fills = vec![];
            let shaped = if shaped_walls.contains(&w.id) { shaped_holes(model, w.id)? } else { BTreeMap::new() };
            for (oid, along, width, sill, oh, kind, side, hinge) in ops {
                // on an arc wall the opening frame sits at the arc point, x along the tangent;
                // `nl`: the wall's left normal there in the wall frame
                let (oc, ox, nl) = match arc {
                    Some(ax) => {
                        let m = ax.chord_point(along + width / 2.0, width);
                        let t = ax.tangent_at(along + width / 2.0);
                        let nn = v2(-t.y, t.x);
                        let (mx, my) = loc(m + nn * (off0 + total / 2.0));
                        let tl = (t.dot(d), t.dot(n));
                        (
                            (mx, my),
                            Some(c.s.add("IFCDIRECTION", &[reals(&[tl.0, tl.1, 0.0])])),
                            (nn.dot(d), nn.dot(n)),
                        )
                    }
                    None => ((along + width / 2.0, off0 + total / 2.0), None, (0.0, 1.0)),
                };
                // across the wall: the box holds the arc over its width, but ends at the centre
                let (od, oy) = arc.map_or((total + 2.0 * OVERCUT, 0.0), |ax| {
                    let (lo, hi) = ax.opening_depth(width, off0 - OVERCUT, off0 + total + OVERCUT);
                    (hi - lo, (hi + lo) / 2.0 - (off0 + total / 2.0))
                });
                let (opl, sol, okind) = if let Some(boxes) = rebated.get(&oid) {
                    let p = c.point3(oc.0, oc.1, sill);
                    let wpl = wpl_of(&mut c);
                    let ax = c.axis3(p, ox);
                    let opl = c.placement(Some(wpl), ax);
                    // each part reaches past the face or into the wider part behind it
                    let last = boxes.len() - 1;
                    let parts = boxes.iter().enumerate().map(|(k, b)| {
                        let s0 = if k == 0 { b[1] - OVERCUT } else { b[1] };
                        let s1 = if k == last || boxes[k + 1][3] - boxes[k + 1][0] > b[3] - b[0] || boxes[k + 1][5] - boxes[k + 1][2] > b[5] - b[2] {
                            b[4] + OVERCUT
                        } else {
                            b[4]
                        };
                        let p2 = c.point2((b[0] + b[3]) / 2.0 - oc.0, (s0 + s1) / 2.0 - oc.1);
                        let pos2 = c.s.add("IFCAXIS2PLACEMENT2D", &[r(p2), s(NONE)]);
                        let rect = c.s.add(
                            "IFCRECTANGLEPROFILEDEF",
                            &[s(".AREA."), s(NONE), r(pos2), real(b[3] - b[0]), real(s1 - s0)],
                        );
                        let o3 = c.point3(0.0, 0.0, b[2] - sill);
                        let sax = c.axis3(o3, None);
                        c.s.add("IFCEXTRUDEDAREASOLID", &[r(rect), r(sax), r(c.dir_z), real(b[5] - b[2])])
                    });
                    (opl, parts.collect::<Vec<_>>(), "SweptSolid")
                } else if let Some((m, _)) = shaped.get(&oid) {
                    let fs = face_set(&mut c, m, |q| {
                        let (x, y) = loc(v2(q.x, q.y));
                        (x, y, q.z - st.base)
                    });
                    let o3 = c.point3(0.0, 0.0, 0.0);
                    let wpl = wpl_of(&mut c);
                    let ax = c.axis3(o3, None);
                    (c.placement(Some(wpl), ax), vec![fs], "Tessellation")
                } else if leaning {
                    // the model's cutter: a box normal to the leaning surface
                    let o = ddc_geom::layered::Opening {
                        along,
                        width,
                        sill,
                        height: oh,
                    };
                    let m = ddc_geom::wall_lean::opening_cutter(&tall[i], w.bulge, &lean, &o);
                    let fs = face_set(&mut c, &m, |q| {
                        let (x, y) = loc(v2(q.x, q.y));
                        (x, y, q.z - st.base)
                    });
                    let o3 = c.point3(0.0, 0.0, 0.0);
                    let wpl = wpl_of(&mut c);
                    let ax = c.axis3(o3, None);
                    (c.placement(Some(wpl), ax), vec![fs], "Tessellation")
                } else {
                    let p = c.point3(oc.0, oc.1, sill);
                    let wpl = wpl_of(&mut c);
                    let ax = c.axis3(p, ox);
                    let opl = c.placement(Some(wpl), ax);
                    let own = if arc.is_none() { &joints[i][..] } else { &[] };
                    let rect = if let Some(ring) = beside_joint(own, &loc, (along, along + width), (off0, off0 + total)) {
                        let mut pts: Vec<u32> = ring.iter().map(|q| c.point2(q.0 - oc.0, q.1 - oc.1)).collect();
                        pts.push(pts[0]);
                        let poly = c.s.add("IFCPOLYLINE", &[list(&pts)]);
                        c.s.add("IFCARBITRARYCLOSEDPROFILEDEF", &[s(".AREA."), s(NONE), r(poly)])
                    } else {
                        let p2 = c.point2(0.0, oy);
                        let pos2 = c.s.add("IFCAXIS2PLACEMENT2D", &[r(p2), s(NONE)]);
                        c.s.add("IFCRECTANGLEPROFILEDEF", &[s(".AREA."), s(NONE), r(pos2), real(width), real(od)])
                    };
                    let o3 = c.point3(0.0, 0.0, 0.0);
                    let sax = c.axis3(o3, None);
                    let sol = c.s.add(
                        "IFCEXTRUDEDAREASOLID",
                        &[r(rect), r(sax), r(c.dir_z), real(oh)],
                    );
                    (opl, vec![sol], "SweptSolid")
                };
                let rep = c.s.add(
                    "IFCSHAPEREPRESENTATION",
                    &[r(body_ctx), text("Body"), text(okind), list(&sol)],
                );
                let opds = c.s.add(
                    "IFCPRODUCTDEFINITIONSHAPE",
                    &[s(NONE), s(NONE), list(&[rep])],
                );
                let open = c.rooted(
                    "IFCOPENINGELEMENT",
                    "opening",
                    oid,
                    &format!("Opening {oid} ({kind})"),
                    &[s(NONE), r(opl), r(opds), s(NONE), s(".OPENING.")],
                );
                c.rel("IFCRELVOIDSELEMENT", "void", oid, &[r(wall), r(open)]);
                if let Some((rule, _)) = placed.get(&oid) {
                    let v = format!("IFCTEXT({})", text(rule));
                    mep::pset(&mut c, "opening-reveal-pset", oid, "DDC_OpeningReveal", open, vec![("Rule", v)]);
                }
                if kind == "door" || kind == "window" {
                    let door = kind == "door";
                    // on a leaning wall the fill turns about its sill line with the cut
                    let (sn, cs) = lean.angle.sin_cos();
                    // where the frame stands across a straight wall; else in its middle
                    let fy = placed.get(&oid).filter(|_| arc.is_none()).map_or(oc.1, |v| v.1);
                    let p = if leaning {
                        // the centre at offset `oo` turns about the sill line: across by
                        // oo (cos - 1) + shift, down by oo sin (radially on an arc wall)
                        let oo = off0 + total / 2.0;
                        let (x, y) = if arc.is_some() {
                            let across = oo * (cs - 1.0) + lean.shift(sill);
                            (oc.0 + nl.0 * across, oc.1 + nl.1 * across)
                        } else {
                            (oc.0, oo * cs + lean.shift(sill))
                        };
                        c.point3(x, y, sill - oo * sn)
                    } else {
                        c.point3(oc.0, fy, sill)
                    };
                    // Doors swing toward their local +Y: opening to the wall's right turns the
                    // door frame by 180 degrees about Z.
                    let xd = if let (Some(ax), Some(ox)) = (arc, ox) {
                        if door && side {
                            let t = ax.tangent_at(along + width / 2.0) * -1.0;
                            Some(c.s.add("IFCDIRECTION", &[reals(&[t.dot(d), t.dot(n), 0.0])]))
                        } else {
                            Some(ox)
                        }
                    } else if door && side {
                        let nx = match c.dir_nx {
                            Some(d) => d,
                            None => {
                                let d = c.s.add("IFCDIRECTION", &[reals(&[-1.0, 0.0, 0.0])]);
                                c.dir_nx = Some(d);
                                d
                            }
                        };
                        Some(nx)
                    } else {
                        None
                    };
                    let ax = if leaning {
                        let up = match arc {
                            Some(_) => [nl.0 * sn, nl.1 * sn, cs],
                            None => [0.0, sn, cs],
                        };
                        let zd = c.s.add("IFCDIRECTION", &[reals(&up)]);
                        let xd = xd.map_or(NONE.to_string(), r);
                        c.s.add("IFCAXIS2PLACEMENT3D", &[r(p), r(zd), xd])
                    } else {
                        c.axis3(p, xd)
                    };
                    let wpl = wpl_of(&mut c);
                    let fpl = c.placement(Some(wpl), ax);
                    // the x axis of the upright frame: the wall's direction at the opening, turned
                    // with the door
                    let t = match arc {
                        Some(ax) => ax.tangent_at(along + width / 2.0),
                        None => d,
                    };
                    let t = if door && side { t * -1.0 } else { t };
                    let at = w.a + d * oc.0 + n * if leaning { oc.1 } else { fy };
                    let f = opening_fill::Fill {
                        opening: oid,
                        door,
                        width,
                        height: oh,
                        area: shaped_areas.get(&oid).copied().unwrap_or(width * oh),
                        swing: (side, hinge),
                        cut: open,
                        placement: fpl,
                        at: [at.x, at.y, w.base_offset + sill, t.y.atan2(t.x)],
                        depth: total,
                    };
                    if let Some(f) = waiting.put(f) {
                        fills.push(f.write_plain(&mut c, body_ctx, q_units));
                    }
                }
            }

            wall_ent.insert(w.id, wall);
            if group.is_some() {
                // the spline wall's quantities went with its IfcWall
                elems.extend(fills);
                continue;
            }
            lap.to("ifc.w.qty");
            // quantities: the model's wall_qty, the net volume that of the body written
            let (takeoff, area): (f64, f64) = wall_qty.get(&w.id).copied().unwrap_or((0.0, 0.0));
            let loose = c.loose.get(&("wall", w.id)).copied().unwrap_or(0.0);
            let net = takeoff + loose;
            let face = faces.get(&w.id).copied().unwrap_or_default();
            let gross = built_gross.get(&w.id).copied().unwrap_or(area * w.height);
            let q = |c: &mut Ctx, name: &str, ent: &str, unit: u32, v: f64| {
                c.s.add(ent, &[text(name), s(NONE), r(unit), real(v), s(NONE)])
            };
            let ql = [
                q(&mut c, "Length", "IFCQUANTITYLENGTH", len_u, length),
                q(&mut c, "Width", "IFCQUANTITYLENGTH", len_u, total),
                // the nominal height: the import takes the drawn height of a trimmed wall from it
                q(&mut c, "Height", "IFCQUANTITYLENGTH", len_u, w.height),
                q(&mut c, "GrossFootprintArea", "IFCQUANTITYAREA", area_u, length * total),
                q(&mut c, "NetFootprintArea", "IFCQUANTITYAREA", area_u, area),
                q(&mut c, "GrossSideArea", "IFCQUANTITYAREA", area_u, face.gross),
                q(&mut c, "NetSideArea", "IFCQUANTITYAREA", area_u, face.net),
                q(&mut c, "NetVolume", "IFCQUANTITYVOLUME", vol_u, net),
                q(&mut c, "GrossVolume", "IFCQUANTITYVOLUME", vol_u, gross),
            ];
            let eq = c.rooted(
                "IFCELEMENTQUANTITY",
                "qto",
                w.id,
                "Qto_WallBaseQuantities",
                &[s(NONE), list(&ql)],
            );
            c.rel(
                "IFCRELDEFINESBYPROPERTIES",
                "qto-rel",
                w.id,
                &[list(&[wall]), r(eq)],
            );
            takeoff_volume(&mut c, ("takeoff-wall", w.id), wall, vol_u, loose, takeoff);
            // niches and holes as drawn; the import takes them only while the body shows them
            if alone && !leaning {
                if let Some(p) = model.wall_profile(w.id).map_err(|e| format!("wall {}: {e}", w.id))? {
                    let label = |v: String| format!("IFCTEXT({})", text(&v));
                    let fields = vec![
                        ("Outline", label(ddc_model::wall_outline_text(&p))),
                        ("Height", label(format!("{:?}", w.height))),
                    ];
                    mep::pset(&mut c, "wall-outline-pset", w.id, super::import::WALL_OUTLINE, wall, fields);
                }
            }
            // which roof the wall follows; the import takes it only while the body agrees
            let leans_to_roof = leaning && w.top.is_some();
            if arc.is_none() && (w.top_roof.is_some() || leans_to_roof || (w.top_auto == 2 && any_roof)) {
                let label = |v: &str| format!("IFCTEXT({})", text(v));
                let axis = [w.a.x, w.a.y, w.b.x, w.b.y, *elev + w.base_offset].map(|v| format!("{v:?}")).join(" ");
                let mut fields = vec![("Auto", label(&w.top_auto.to_string())), ("Axis", label(&axis))];
                if let Some(id) = w.top_roof {
                    fields.push(("Roof", label(c.g.get("roof", id).trim_matches('\''))));
                }
                for (name, line) in [("Top", &w.top), ("Core", &w.top_core)] {
                    if let Some(t) = line {
                        fields.push((name, label(&ddc_model::top_profile_text(t))));
                    }
                }
                if let Some(m) = lean_measure.filter(|_| leans_to_roof) {
                    let row = |v: &[f64]| v.iter().map(|v| format!("{v:?}")).collect::<Vec<_>>().join(" ");
                    fields.push(("Lean", label(&row(&[w.lean.angle, w.lean.top_scale, w.height, tall[i].height]))));
                    fields.push(("Body", label(&row(&m))));
                }
                mep::pset(&mut c, "wall-top-pset", w.id, "DDC_WallTop", wall, fields);
            }
            elems.push(wall);
            elems.extend(fills);
        }
        lap.to("ifc.c.geo");
        let g = Geo {
            storey_pl: pl,
            body_ctx,
            axis_ctx,
            dir_down,
            units: q_units,
        };
        lap.to("ifc.c.slabs");
        part("slabs", slabs(&mut c, model, *lid, &g, &slab_sets, &mut elems))?;
        lap.to("ifc.c.wall_joins");
        wall_joins(&mut c, &walls, &wall_ent);
        lap.to("ifc.c.curtain");
        part("curtain walls", curtain_walls(&mut c, model, *lid, *elev, &g, axis_ctx, &mut elems))?;
        lap.to("ifc.c.separators");
        let seps = part("room separators", separators(&mut c, model, *lid, &g, axis_ctx, &mut elems))?;
        lap.to("ifc.c.spaces");
        let spaces = part("rooms", spaces(
            &mut c,
            model,
            *lid,
            &g,
            &wall_ent,
            &wall_ext,
            &seps,
            &mut room_spaces,
            &open_rooms,
        ))?;
        lap.to("ifc.c.components");
        part("components", components(
            &mut c,
            model,
            *lid,
            *elev,
            &g,
            &mut comp_maps,
            &mut mep_out.comps,
            &mut comp_type_out,
            &mut waiting,
            &mut elems,
        ))?;
        lap.to("ifc.c.waiting");
        for f in waiting.rest() {
            elems.push(f.write_plain(&mut c, body_ctx, q_units));
        }
        lap.to("ifc.c.extra");
        part("roofs, columns and beams", parts::start("roofs, columns and beams").and_then(|()| extra::all(
            &mut c, model, &extra, &slab_sets, *lid, *elev, &g, &mut elems,
        )))?;
        lap.to("ifc.c.solids");
        part("solids", solids::solids(
            &mut c,
            model,
            *lid,
            *elev,
            &g,
            &mut solid_voids,
            &mut solid_asm,
            &mut elems,
        ))?;
        lap.to("ifc.c.comp_voids");
        part("component voids", solids::component_voids(&mut c, model, *lid, *elev, &g, &mut solid_voids))?;
        lap.to("ifc.c.freeform");
        part("freeforms", freeform::freeforms(&mut c, model, *lid, &g, &mut elems))?;
        lap.to("ifc.c.masses");
        part("masses", adv::masses(&mut c, model, *lid, *elev, &g, &mut mass_joins, &mut elems))?;
        lap.to("ifc.c.panel");
        part("panel systems", panel_system::panel_systems(&mut c, model, *lid, *elev, &g, &mut elems))?;
        lap.to("ifc.c.shells");
        part("shells", shell_elem::shells(&mut c, model, *lid, &g, &mut elems))?;
        lap.to("ifc.c.mep_runs");
        part("runs of services", mep::runs(
            &mut c,
            model,
            &net,
            *lid,
            *elev,
            &g,
            &mut mep_out,
            &mut elems,
        ))?;
        lap.to("ifc.c.mep_cables");
        part("cables", mep::cables(&mut c, model, *lid, *elev, &g, &mut mep_out, &mut elems))?;
        lap.to("ifc.c.mep_dev");
        part("devices", mep::devices(&mut c, model, *elev, &g, &mut mep_out))?;
        lap.to("ifc.c.structure");
        part("structure", structure::export(&mut c, &struct_bodies, *lid, *elev, &g, &mut elems))?;
        lap.to("ifc.c.roof_edge");
        part("roof edges", roof_edge::items(&mut c, model, *lid, *elev, &g, &mut elems))?;
        lap.to("ifc.c.rebar");
        part("reinforcement", rebar::bars(&mut c, model, *lid, *elev, &g, &mut elems))?;
        lap.to("ifc.c.ramps");
        part("ramps", ramps::items(&mut c, model, *lid, *elev, &g, &mut elems))?;
        lap.to("ifc.c.stairs");
        part("stairs", stairs::stairs(&mut c, model, *lid, *elev, &g, &mut elems))?;
        lap.to("ifc.c.railings");
        part("railings", stairs::railings(&mut c, model, *lid, *elev, &g, &mut elems))?;
        lap.to("ifc.lvl.tail");
        storey_walls.push((storey, elems));
        storey_spaces.push((storey, spaces));
    }
    lap.to("ifc.post.zones");
    part("zones", ramps::zones(&mut c, model, &room_spaces))?;
    part("ceilings of rooms", covers::ceilings(&mut c, model, &room_spaces))?;
    part("types", library_types::write(&mut c, model, &layer_sets))?;
    // void hosts may sit on other levels: relate after all levels
    solids::relate_voids(&mut c, &solid_voids);
    let places: HashMap<i64, (u32, f64)> = levels.iter().zip(&storey_pls).map(|(l, p)| (l.0, (*p, l.2))).collect();
    let lost = part("cuts", cuts::write(&mut c, model, &cut, body_ctx, &places))?;
    c.g.cuts_lost = [cut.failed.clone(), lost].concat();
    let level_ids: Vec<i64> = levels.iter().map(|l| l.0).collect();
    solids::assemblies(&mut c, &solid_asm, &level_ids, &storey_pls, &mut storey_walls);
    part("component types", comp_types::write(&mut c, model, &comp_type_out))?;
    let comp_typed: std::collections::HashSet<u32> = comp_type_out.values().flat_map(|t| t.members.iter().copied()).collect();
    lap.to("ifc.post.classify");
    part("classification", classify_auto::write(&mut c, model, &wall_ext))?;
    part("element types", elem_types::write(&mut c, model, [len_u, area_u, vol_u, ang_u], &comp_typed))?;
    c.s.alive()?;
    for (k, (storey, sp)) in storey_spaces.iter().enumerate() {
        if !sp.is_empty() {
            c.rel(
                "IFCRELAGGREGATES",
                "agg-storey",
                levels[k].0,
                &[r(*storey), list(sp)],
            );
        }
    }
    lap.to("ifc.post.mep");
    part("services", mep::finish(&mut c, model, &net, &mep_out))?;
    part("circuits", mep::circuits(&mut c, model, building, &mep_out))?;
    part("analytical model", rebar::analysis(&mut c, model, ctx, building))?;
    // after the products: it asks which elements the file has
    loads::kept_loads(&mut c, model);
    lap.to("ifc.post.grids");
    part("grids", grids(
        &mut c,
        model,
        axis_ctx,
        &levels,
        &storey_pls,
        &mut storey_walls,
    ))?;
    if !storeys.is_empty() {
        c.rel(
            "IFCRELAGGREGATES",
            "agg-building",
            0,
            &[r(building), list(&storeys)],
        );
    }
    lap.to("ifc.post.contain");
    for (k, (storey, elems)) in storey_walls.iter().enumerate() {
        if !elems.is_empty() {
            c.rel(
                "IFCRELCONTAINEDINSPATIALSTRUCTURE",
                "contain",
                levels[k].0,
                &[list(elems), r(*storey)],
            );
        }
    }
    lap.to("ifc.post.userprops");
    let marks = phasing::marks(&mut c, model)?;
    part("properties", userprops::write(&mut c, model, [len_u, area_u, vol_u, ang_u], &wall_ext, &marks))?;
    phasing::write(&mut c, &marks);
    for (class, n) in std::mem::take(&mut c.proxied) {
        c.g.warnings.push(format!("{n} {class}: written as IfcBuildingElementProxy, not as their own class"));
    }
    provenance::write(&mut c, model);
    lap.to("ifc.end");
    Ok((c.s, c.g))
}

/// Components: one IfcRepresentationMap (exact swept solids where the family has them, else a
/// triangulated body, in the family frame) per type and
/// instance values, placed by IfcMappedItem; a mirrored instance maps with x scale −1. The exact
/// definition, type, values and placement go to `DDC_Component`, so a round trip is exact.
#[allow(clippy::too_many_arguments)]
fn components(
    c: &mut Ctx,
    model: &Model,
    level: i64,
    elev: f64,
    g: &Geo,
    maps: &mut BTreeMap<(i64, String), u32>,
    ents: &mut BTreeMap<i64, u32>,
    types: &mut BTreeMap<i64, comp_types::Members>,
    waiting: &mut opening_fill::Waiting,
    out: &mut Vec<u32>,
) -> Result<(), String> {
    struct Row {
        id: i64,
        ctype: i64,
        vals: String,
        local: [f64; 4],
        mirror: i64,
        host: [Option<i64>; 3],
        plumb: Option<i64>,
        tilt: Option<String>,
        /// Its own tilt with the slope of its roof, when that adds one.
        lean: Option<String>,
        world: [f64; 4],
        wmirror: i64,
        volume: f64,
        def: String,
        tname: String,
        tvals: String,
        fname: String,
    }
    let sql = model.sql();
    let rows: Vec<Row> = {
        let mut st = sql
            .prepare(
                "SELECT c.id,c.ctype,c.vals,c.x,c.y,c.z,c.rotation,c.mirror,c.host_wall,c.host_slab,\
                 q.wx,q.wy,q.wz,q.wrot,q.wmirror,q.volume,f.def,t.name,t.vals,f.name,\
                 c.host_roof,c.host_plumb,c.tilt,(SELECT k.tilt FROM comp_lean k WHERE k.comp=c.id) \
                 FROM comp c JOIN comp_qty q ON q.comp=c.id JOIN comp_type t ON t.id=c.ctype \
                 JOIN comp_family f ON f.id=t.family \
                 WHERE COALESCE((SELECT w.level FROM opening_comp oc JOIN opening o ON o.id=oc.opening \
                 JOIN wall w ON w.id=o.wall WHERE oc.comp=c.id), c.level)=?1 \
                 AND c.id NOT IN (SELECT comp FROM solid_comp) ORDER BY c.id",
            )
            .or_else(db)?;
        let rows = st
            .query_map([level], |x| {
                Ok(Row {
                    id: x.get(0)?,
                    ctype: x.get(1)?,
                    vals: x.get(2)?,
                    local: [x.get(3)?, x.get(4)?, x.get(5)?, x.get(6)?],
                    mirror: x.get(7)?,
                    host: [x.get(8)?, x.get(9)?, x.get(20)?],
                    plumb: x.get(21)?,
                    tilt: x.get(22)?,
                    lean: x.get(23)?,
                    world: [x.get(10)?, x.get(11)?, x.get(12)?, x.get(13)?],
                    wmirror: x.get(14)?,
                    volume: x.get(15)?,
                    def: x.get(16)?,
                    tname: x.get(17)?,
                    tvals: x.get(18)?,
                    fname: x.get(19)?,
                })
            })
            .or_else(db)?;
        rows.collect::<Result<_, _>>().or_else(db)?
    };
    let classes = model.ifc_class_table().map_err(|e| e.to_string())?;
    let label = |v: &str| format!("IFCLABEL({})", text(v));
    let ftext = |v: &str| format!("IFCTEXT({})", text(v));
    let num = |v: f64| format!("{v:?}");
    let mut finishes: BTreeMap<u32, Vec<(i64, u32)>> = BTreeMap::new();
    // components are exported at the detail the 3D view shows
    let lod = model.view_lod(ddc_model::ViewKey::ThreeD).unwrap_or(ddc_model::Lod::Medium);
    for w in rows {
        let (fam, res, mut built) = model
            .component_built(w.id, lod)
            .map_err(|e| e.to_string())?;
        // walls of different thickness make different bodies from the same values
        let host = res.nums.get(ddc_geom::component::HOST_THICKNESS).map(|t| format!("|{}", t.v));
        let key = (w.ctype, w.vals.clone() + host.as_deref().unwrap_or_default());
        let plant = fam.solids.iter().any(|s| matches!(s.shape, ddc_geom::component::Shape::Plant { .. }));
        // a plant is exported at the detail the views draw it from afar (a few hundred
        // triangles): a site of hundreds of trees stays a file a viewer opens
        if plant && !maps.contains_key(&key) {
            built = model
                .component_built(w.id, ddc_model::Lod::Coarse)
                .map_err(|e| e.to_string())?
                .2;
        }
        let map = match maps.get(&key) {
            Some(&m) => m,
            None => {
                let exact = if plant { None } else { fam.exact_bodies(&res, lod) };
                let m = family_exact::map(c, g, exact, &built);
                maps.insert(key, m);
                m
            }
        };
        let (wx, wy, wz, wr) = (w.world[0], w.world[1], w.world[2] - elev, w.world[3]);
        // the component of a door or window opening is the element that fills it
        let fill = waiting.take(w.id);
        let op = if let Some(f) = &fill {
            f.operator(c, [wx, wy, wz, wr], w.wmirror != 0)
        } else if w.wmirror != 0 {
            let o = c.point3(0.0, 0.0, 0.0);
            c.s.add(
                "IFCCARTESIANTRANSFORMATIONOPERATOR3DNONUNIFORM",
                &[
                    s(NONE),
                    s(NONE),
                    r(o),
                    real(-1.0),
                    s(NONE),
                    real(1.0),
                    real(1.0),
                ],
            )
        } else {
            let o = c.point3(0.0, 0.0, 0.0);
            c.s.add(
                "IFCCARTESIANTRANSFORMATIONOPERATOR3D",
                &[s(NONE), s(NONE), r(o), s(NONE), s(NONE)],
            )
        };
        let item = c.s.add("IFCMAPPEDITEM", &[r(map), r(op)]);
        let rep = c.s.add(
            "IFCSHAPEREPRESENTATION",
            &[
                r(g.body_ctx),
                text("Body"),
                text("MappedRepresentation"),
                list(&[item]),
            ],
        );
        let pds = c.s.add(
            "IFCPRODUCTDEFINITIONSHAPE",
            &[s(NONE), s(NONE), list(&[rep])],
        );
        let (class, pre) = ddc_model::ifc_of(&classes, &fam);
        let name = format!("{}:{}", w.fname, w.tname);
        let ent = if let Some(f) = &fill {
            c.fill_of.insert(w.id, f.opening);
            // the operation its joints show, as on the type; a body whose x runs against the
            // door's slides the other way
            let against = (w.wmirror != 0) != ((wr - f.at[3]).cos() < 0.0);
            let moving = (fam.category.name() == "door" && matches!(pre, "" | "DOOR" | "NOTDEFINED"))
                .then(|| fam.door_operation(&res))
                .flatten();
            // the side the joints or the family statement name, seen from the door's own face
            let op = match moving.unwrap_or(pre) {
                "SLIDING_TO_LEFT" if against => "SLIDING_TO_RIGHT",
                "SLIDING_TO_RIGHT" if against => "SLIDING_TO_LEFT",
                op => op,
            };
            let look = opening_fill::Look { name: &name, type_name: &w.tname, predefined: op };
            f.write(c, pds, g.units, Some(&look))
        } else {
            let p = c.point3(wx, wy, wz);
            let ax = if w.tilt.is_some() || w.lean.is_some() {
                // the mirror is in the operator above: the axes are those of the turn alone
                let at = model.component_quantities(w.id).map_err(|e| e.to_string())?.placement;
                let m = ddc_model::Placement { mirror: false, ..at }.matrix();
                let zd = c.s.add("IFCDIRECTION", &[reals(&[m[2], m[6], m[10]])]);
                let xd = c.s.add("IFCDIRECTION", &[reals(&[m[0], m[4], m[8]])]);
                c.s.add("IFCAXIS2PLACEMENT3D", &[r(p), r(zd), r(xd)])
            } else {
                let xd = c.s.add("IFCDIRECTION", &[reals(&[wr.cos(), wr.sin(), 0.0])]);
                c.axis3(p, Some(xd))
            };
            let pl = c.placement(Some(g.storey_pl), ax);
            let class = class.to_ascii_uppercase();
            let mut args = vec![text(&w.tname), r(pl), r(pds), s(NONE)];
            args.extend(opening_fill::after_tag(&class, pre, (res.num("Height"), res.num("Width")), None));
            c.rooted(&class, "comp", w.id, &name, &args)
        };
        let (hk, hg) = match w.host {
            [Some(h), ..] => ("wall", c.g.get("wall", h)),
            [_, Some(h), _] => ("slab", c.g.get("slab", h)),
            [.., Some(h)] => ("roof", c.g.get("roof", h)),
            _ => ("", String::new()),
        };
        let lp = w.local.map(num).join(" ");
        let wp = [wx, wy, wz, wr].map(num).join(" ");
        let fields = [
            ("Family", label(&w.fname)),
            ("Type", label(&w.tname)),
            ("Category", label(fam.category.name())),
            ("Definition", ftext(&w.def)),
            ("TypeValues", ftext(&w.tvals)),
            ("Values", ftext(&w.vals)),
            ("Local", label(&format!("{lp} {}", w.mirror))),
            ("World", label(&format!("{wp} {}", w.wmirror))),
            ("HostKind", label(hk)),
            ("Host", label(hg.trim_matches('\''))),
            ("Volume", format!("IFCVOLUMEMEASURE({})", real(w.volume))),
        ];
        // a fill stands under the id of the door; the import finds the component by its own
        let own = fill.as_ref().map(|f| {
            let (side, hinge) = f.swing;
            [
                ("GlobalId", label(c.g.get("comp", w.id).trim_matches('\''))),
                ("Swing", label(&format!("{} {}", side as i64, hinge as i64))),
            ]
        });
        let stand = [
            ("Tilt", w.tilt.as_deref().map(label)),
            ("WorldTilt", w.lean.as_deref().map(label)),
            ("Plumb", w.host[2].and(w.plumb).map(|p| label(&p.to_string()))),
        ];
        let props: Vec<u32> = fields
            .into_iter()
            .chain(own.into_iter().flatten())
            .chain(stand.into_iter().filter_map(|(n, v)| Some((n, v?))))
            // the choice of this project, for the way back
            .chain(classes.get(fam.category.name()).map(|v| ("IfcClass", label(v))))
            .map(|(n, v)| {
                c.s.add("IFCPROPERTYSINGLEVALUE", &[text(n), s(NONE), v, s(NONE)])
            })
            .collect();
        let set = c.rooted(
            "IFCPROPERTYSET",
            "comp-pset",
            w.id,
            "DDC_Component",
            &[list(&props)],
        );
        c.rel(
            "IFCRELDEFINESBYPROPERTIES",
            "comp-pset-rel",
            w.id,
            &[list(&[ent]), r(set)],
        );
        if !adv::legacy() {
            works::write(c, w.id, ent, &fam.recipes, &res);
        }
        if plant {
            // what a landscape take-off asks of a tree
            let mut pl: Vec<(&str, String)> = vec![("Species", label(&w.tname))];
            if let Some(b) = res.texts.get("Botanical").filter(|b| !b.trim().is_empty()) {
                pl.push(("BotanicalName", label(b.trim())));
            }
            if let Some(p) = ddc_geom::component::plant_of(&fam, &res) {
                pl.push(("Form", label(p.form.name())));
                for (name, v) in [("Height", p.height), ("CrownDiameter", p.crown), ("TrunkDiameter", p.trunk), ("ClearHeight", p.clear)] {
                    pl.push((name, format!("IFCLENGTHMEASURE({})", real(v))));
                }
                pl.push(("FoliageFullness", format!("IFCREAL({})", real(p.leaf))));
                pl.push(("GrowthSeed", format!("IFCINTEGER({})", p.seed as i64)));
            }
            // the library's Season codes: when the type stands in leaf
            let season = res.nums.get("Season").map(|q| q.v.round() as i64).and_then(|k| {
                ["summer", "autumn", "winter", "spring", "evergreen"].get(usize::try_from(k).ok()?).copied()
            });
            if let Some(sn) = season {
                pl.push(("Season", label(sn)));
            }
            for s in fam.solids.iter().filter(|s| matches!(s.shape, ddc_geom::component::Shape::Plant { .. })) {
                if let Some(m) = &s.material {
                    use ddc_geom::component::{plant::Organ, Shape};
                    let name = match s.shape {
                        Shape::Plant { organ: Organ::Wood, .. } => "BarkMaterial",
                        Shape::Plant { organ: Organ::Shade, .. } => "InnerCrownMaterial",
                        Shape::Plant { organ: Organ::Light, .. } => "LitCrownMaterial",
                        Shape::Plant { organ: Organ::Streak, .. } => "BarkStreakMaterial",
                        _ => "FoliageMaterial",
                    };
                    pl.push((name, label(&res.material_name(m))));
                }
            }
            let ps: Vec<u32> = pl
                .into_iter()
                .map(|(k, v)| c.s.add("IFCPROPERTYSINGLEVALUE", &[text(k), s(NONE), v, s(NONE)]))
                .collect();
            let pset = c.rooted("IFCPROPERTYSET", "comp-plant-pset", w.id, "DDC_Vegetation", &[list(&ps)]);
            c.rel("IFCRELDEFINESBYPROPERTIES", "comp-plant-rel", w.id, &[list(&[ent]), r(pset)]);
        }
        if let Some(&def) = c.comp_finish.get(&map) {
            finishes.entry(def).or_default().push((w.id, ent));
        }
        let t = types.entry(w.ctype).or_default();
        t.members.push(ent);
        // the type shows its own values: the map of an instance without overrides
        if t.map.is_none() || w.vals.trim().is_empty() {
            t.map = Some(map);
        }
        ents.insert(w.id, ent);
        out.push(ent);
    }
    for (def, of) in finishes {
        let objs: Vec<u32> = of.iter().map(|x| x.1).collect();
        c.rel("IFCRELASSOCIATESMATERIAL", "comp-mat", of[0].0, &[list(&objs), r(def)]);
    }
    Ok(())
}

/// Grids: one IfcGrid per storey of the axes' base level (no base — first storey); axes whose
/// name starts with a digit go to U, others to V. Bubbles, level range, exact bulge and order are
/// kept in the `DDC_Grid` property set, so a round trip is exact.
fn grids(
    c: &mut Ctx,
    model: &Model,
    axis_ctx: u32,
    levels: &[(i64, String, f64)],
    storey_pls: &[u32],
    storey_walls: &mut [(u32, Vec<u32>)],
) -> Result<(), String> {
    let gs = model.grids().map_err(|e| e.to_string())?;
    if gs.is_empty() || storey_pls.is_empty() {
        return Ok(());
    }
    let lname = |l: Option<i64>| {
        l.and_then(|l| levels.iter().find(|x| x.0 == l))
            .map_or(String::new(), |x| x.1.clone())
    };
    let mut groups: BTreeMap<usize, Vec<(usize, &ddc_model::Grid)>> = BTreeMap::new();
    for (k, g) in gs.iter().enumerate() {
        let si = g
            .spec
            .base_level
            .and_then(|l| levels.iter().position(|x| x.0 == l))
            .unwrap_or(0);
        groups.entry(si).or_default().push((k, g));
    }
    for (si, members) in groups {
        let lid = &levels[si].0;
        let (mut u, mut v, mut curves, mut props) = (vec![], vec![], vec![], vec![]);
        for (k, g) in &members {
            let sp = &g.spec;
            let curve = if sp.bulge == 0.0 {
                let (p0, p1) = (c.point2(sp.a.0, sp.a.1), c.point2(sp.b.0, sp.b.1));
                c.s.add("IFCPOLYLINE", &[list(&[p0, p1])])
            } else {
                let m = sp.curve().mid();
                let coords = [sp.a, (m.x, m.y), sp.b]
                    .iter()
                    .map(|p| reals(&[p.0, p.1]))
                    .collect::<Vec<_>>()
                    .join(",");
                let pl =
                    c.s.add("IFCCARTESIANPOINTLIST2D", &[format!("({coords})"), s(NONE)]);
                c.s.add(
                    "IFCINDEXEDPOLYCURVE",
                    &[r(pl), "(IFCARCINDEX((1,2,3)))".into(), s(".F.")],
                )
            };
            curves.push(curve);
            let ax = c.s.add("IFCGRIDAXIS", &[text(&g.name), r(curve), s(".T.")]);
            if g.name.starts_with(|ch: char| ch.is_ascii_digit()) {
                u.push(ax);
            } else {
                v.push(ax);
            }
            let bub = sp.bubble_start as i64 | (sp.bubble_end as i64) << 1;
            let val = format!(
                "ord={k};bubbles={bub};base={};top={};bulge={}",
                lname(sp.base_level),
                lname(sp.top_level),
                real(sp.bulge)
            );
            props.push(c.s.add(
                "IFCPROPERTYSINGLEVALUE",
                &[
                    text(&g.name),
                    s(NONE),
                    format!("IFCLABEL({})", text(&val)),
                    s(NONE),
                ],
            ));
        }
        let set = c.s.add("IFCGEOMETRICCURVESET", &[list(&curves)]);
        let rep = c.s.add(
            "IFCSHAPEREPRESENTATION",
            &[
                r(axis_ctx),
                text("FootPrint"),
                text("GeometricCurveSet"),
                list(&[set]),
            ],
        );
        let pds = c.s.add(
            "IFCPRODUCTDEFINITIONSHAPE",
            &[s(NONE), s(NONE), list(&[rep])],
        );
        let p = c.point3(0.0, 0.0, 0.0);
        let ax = c.axis3(p, None);
        let pl = c.placement(Some(storey_pls[si]), ax);
        // the IfcGrid keeps the GlobalId of the first imported axis row that has one
        let via: Vec<(&'static str, i64)> = members.iter().map(|(_, g)| ("grid", g.id)).collect();
        c.g.get_via("grid", *lid, &via);
        let grid = c.rooted(
            "IFCGRID",
            "grid",
            *lid,
            "Grid",
            &[
                s(NONE),
                r(pl),
                r(pds),
                list(&u),
                list(&v),
                s(NONE),
                s(".RECTANGULAR."),
            ],
        );
        let pset = c.rooted(
            "IFCPROPERTYSET",
            "grid-pset",
            *lid,
            "DDC_Grid",
            &[list(&props)],
        );
        c.rel(
            "IFCRELDEFINESBYPROPERTIES",
            "grid-pset-rel",
            *lid,
            &[list(&[grid]), r(pset)],
        );
        storey_walls[si].1.push(grid);
    }
    Ok(())
}

/// Ring with arc edges as IfcIndexedPolyCurve (IfcLineIndex / IfcArcIndex), in the wall frame.
fn indexed_curve(c: &mut Ctx, ring: &BulgeRing, loc: &dyn Fn(V2) -> (f64, f64)) -> u32 {
    let n = ring.pts.len();
    let mut pts: Vec<(f64, f64)> = vec![];
    let mut segs: Vec<String> = vec![];
    for i in 0..n {
        let (p, q, b) = (ring.pts[i], ring.pts[(i + 1) % n], ring.bulges[i]);
        let start = pts.len() + 1;
        pts.push(loc(p));
        let end = if i + 1 == n {
            1
        } else {
            pts.len() + 1 + (b != 0.0) as usize
        };
        if b != 0.0 {
            pts.push(loc(edge_mid(p, q, b)));
            segs.push(format!("IFCARCINDEX(({start},{},{end}))", start + 1));
        } else {
            segs.push(format!("IFCLINEINDEX(({start},{end}))"));
        }
    }
    let coords: Vec<String> = pts.iter().map(|p| reals(&[p.0, p.1])).collect();
    let list2 = c.s.add(
        "IFCCARTESIANPOINTLIST2D",
        &[format!("({})", coords.join(",")), s(NONE)],
    );
    c.s.add(
        "IFCINDEXEDPOLYCURVE",
        &[r(list2), format!("({})", segs.join(",")), s(".F.")],
    )
}

/// Profile of plan rings (outer CCW, holes CW), shifted by `-o`.
fn profile_def(c: &mut Ctx, rings: &[Vec<(f64, f64)>], o: (f64, f64)) -> u32 {
    let mut curves = vec![];
    for ring in rings {
        let mut pts: Vec<u32> = ring
            .iter()
            .map(|q| c.point2(q.0 - o.0, q.1 - o.1))
            .collect();
        pts.push(pts[0]);
        curves.push(c.s.add("IFCPOLYLINE", &[list(&pts)]));
    }
    if curves.len() == 1 {
        c.s.add(
            "IFCARBITRARYCLOSEDPROFILEDEF",
            &[s(".AREA."), s(NONE), r(curves[0])],
        )
    } else {
        c.s.add(
            "IFCARBITRARYPROFILEDEFWITHVOIDS",
            &[s(".AREA."), s(NONE), r(curves[0]), list(&curves[1..])],
        )
    }
}

/// Longer and shorter side of a rectangular outline, turned or tilted in any way; None for
/// another outline. Points along a straight side do not count as corners.
fn rect_sides(ring: &[ddc_geom::V3]) -> Option<(f64, f64)> {
    // points rounded to the millimetre; a hundredth of the short side where that is less
    let tol = (0.01 * near_rect(ring)?.1).min(2e-3);
    let mut pts: Vec<ddc_geom::V3> = vec![];
    for &p in ring {
        if pts.last().is_none_or(|q| (p - *q).len() > tol) {
            pts.push(p);
        }
    }
    while pts.len() > 1 && (pts[pts.len() - 1] - pts[0]).len() <= tol {
        pts.pop();
    }
    let n = pts.len();
    let corner = |i: usize| {
        let (a, b) = (pts[(i + n - 1) % n], pts[(i + 1) % n]);
        let l = (b - a).len();
        l <= tol || (pts[i] - a).cross(b - a).len() / l > tol
    };
    let c: Vec<ddc_geom::V3> = (0..n).filter(|&i| corner(i)).map(|i| pts[i]).collect();
    if c.len() != 4 {
        return None;
    }
    let on_side = |p: ddc_geom::V3| {
        (0..4).any(|i| {
            let d = c[(i + 1) % 4] - c[i];
            let t = ((p - c[i]).dot(d) / d.dot(d)).clamp(0.0, 1.0);
            (p - c[i] - d * t).len() <= tol
        })
    };
    // a flat arc of many short steps has no corners of its own, but leaves the side
    if !ring.iter().all(|&p| on_side(p)) {
        return None;
    }
    let (u, v) = (c[1] - c[0], c[3] - c[0]);
    let even = (c[2] - c[1] - v).len() <= tol && ((c[2] - c[0]).len() - (c[3] - c[1]).len()).abs() <= tol;
    even.then(|| (u.len().max(v.len()), u.len().min(v.len())))
}

/// Sides, longer first, of the smallest box around an outline that all but fills it: a rectangle
/// with a small notch, a cut corner or rough corners.
fn near_rect(ring: &[ddc_geom::V3]) -> Option<(f64, f64)> {
    let n = ring.len();
    let o = *ring.first()?;
    let next = |i: usize| ring[(i + 1) % n];
    let normal = (0..n).fold(ddc_geom::v3(0.0, 0.0, 0.0), |s, i| s + (ring[i] - o).cross(next(i) - o));
    let area = normal.len() / 2.0;
    if area.is_nan() || area <= 1e-9 {
        return None;
    }
    let z = normal.normalized();
    let span = |d: ddc_geom::V3| {
        let (lo, hi) = ring.iter().map(|&p| (p - o).dot(d)).fold((f64::MAX, f64::MIN), |(l, h), x| (l.min(x), h.max(x)));
        hi - lo
    };
    // one side of the smallest box lies along the outline; a long outline is sampled
    let boxes = (0..n).step_by(n / 64 + 1).filter_map(|i| {
        let e = next(i) - ring[i];
        (e.len() > 1e-4).then(|| {
            let u = e.normalized();
            (span(u), span(z.cross(u)))
        })
    });
    let (a, b) = boxes.min_by(|p, q| (p.0 * p.1).total_cmp(&(q.0 * q.1)))?;
    (area >= 0.98 * a * b).then(|| (a.max(b), a.min(b)))
}

fn ring_len(r: &[(f64, f64)]) -> f64 {
    (0..r.len())
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            (b.0 - a.0).hypot(b.1 - a.1)
        })
        .sum()
}

fn ring_area(r: &[(f64, f64)]) -> f64 {
    let n = r.len();
    (0..n)
        .map(|i| r[i].0 * r[(i + 1) % n].1 - r[(i + 1) % n].0 * r[i].1)
        .sum::<f64>()
        / 2.0
}

/// IfcRelConnectsPathElements where the axes of two straight walls meet end to end (to 1 mm).
fn wall_joins(c: &mut Ctx, walls: &[WallRow], wall_ent: &BTreeMap<i64, u32>) {
    let key = |p: V2| ((p.x * 1000.0).round() as i64, (p.y * 1000.0).round() as i64);
    let mut at: BTreeMap<(i64, i64), Vec<(i64, bool)>> = BTreeMap::new();
    for w in walls
        .iter()
        .filter(|w| w.bulge == 0.0 && wall_ent.contains_key(&w.id))
    {
        at.entry(key(w.a)).or_default().push((w.id, false));
        at.entry(key(w.b)).or_default().push((w.id, true));
    }
    let end = |at_end: bool| if at_end { ".ATEND." } else { ".ATSTART." };
    for ends in at.values() {
        for (i, &(wa, ea)) in ends.iter().enumerate() {
            for &(wb, eb) in &ends[i + 1..] {
                if wa == wb {
                    continue;
                }
                let id = wa * (1 << 31) + wb * 4 + i64::from(ea) * 2 + i64::from(eb);
                c.rel(
                    "IFCRELCONNECTSPATHELEMENTS",
                    "wall-join",
                    id,
                    &[
                        s(NONE),
                        r(wall_ent[&wa]),
                        r(wall_ent[&wb]),
                        list(&[]),
                        list(&[]),
                        s(end(ea)),
                        s(end(eb)),
                    ],
                );
            }
        }
    }
}

/// `Prefix:Type name:id`, or `Prefix id` when the type has no name.
fn labelled(sql: &rusqlite::Connection, prefix: &str, table: &str, type_id: i64, id: i64) -> String {
    let name: String = sql
        .query_row(&format!("SELECT name FROM {table} WHERE id=?1"), [type_id], |x| x.get(0))
        .unwrap_or_default();
    if name.is_empty() {
        format!("{prefix} {id}")
    } else {
        format!("{prefix}:{name}:{id}")
    }
}

/// Shared ids for slab and space bodies of one storey.
struct Geo {
    storey_pl: u32,
    body_ctx: u32,
    axis_ctx: u32,
    dir_down: u32,
    /// Length, area, volume units.
    units: [u32; 3],
}

/// Holes of a wall drawn by the family of their door or window: opening -> (body, area).
fn shaped_holes(model: &Model, wall: i64) -> Result<BTreeMap<i64, (ddc_geom::mesh::Mesh, f64)>, String> {
    let rows: Vec<(i64, i64, f64)> = {
        let mut st = model
            .sql()
            .prepare_cached(
                "SELECT s.opening, c.comp, s.area FROM opening_shape s JOIN opening_comp c ON c.opening=s.opening \
                 JOIN opening o ON o.id=s.opening WHERE o.wall=?1",
            )
            .map_err(|e| e.to_string())?;
        let it = st.query_map([wall], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?))).map_err(|e| e.to_string())?;
        it.collect::<Result<_, _>>().map_err(|e| e.to_string())?
    };
    let mut out = BTreeMap::new();
    for (o, comp, area) in rows {
        let ms = model.host_void_meshes(comp).map_err(|e| e.to_string())?;
        out.insert(o, (ddc_geom::mesh_ops::merge(&ms.iter().collect::<Vec<_>>()), area));
    }
    Ok(out)
}

/// Quantity: (name, unit 0=length 1=area 2=volume, value).
type Q<'a> = (&'a str, usize, f64);

fn qto(c: &mut Ctx, g: &Geo, kind: &str, id: i64, name: &str, el: u32, q: &[Q]) {
    qto_kg(c, g, kind, id, name, el, q, None);
}

/// `qto` with `GrossWeight` and `NetWeight` in kg (the mass unit entity, gross, net), for an
/// element whose material has a density.
#[allow(clippy::too_many_arguments)]
fn qto_kg(c: &mut Ctx, g: &Geo, kind: &str, id: i64, name: &str, el: u32, q: &[Q], kg: Option<(u32, f64, f64)>) {
    let ents = ["IFCQUANTITYLENGTH", "IFCQUANTITYAREA", "IFCQUANTITYVOLUME"];
    let mut ql: Vec<u32> = q
        .iter()
        .map(|(n, k, v)| {
            c.s.add(
                ents[*k],
                &[text(n), s(NONE), r(g.units[*k]), real(*v), s(NONE)],
            )
        })
        .collect();
    if let Some((unit, gross, net)) = kg.filter(|k| k.1.is_finite() && k.1 > 0.0 && k.2.is_finite()) {
        for (n, w) in [("GrossWeight", gross), ("NetWeight", net)] {
            ql.push(c.s.add("IFCQUANTITYWEIGHT", &[text(n), s(NONE), r(unit), real(w), s(NONE)]));
        }
    }
    let eq = c.rooted("IFCELEMENTQUANTITY", kind, id, name, &[s(NONE), list(&ql)]);
    c.rel(
        "IFCRELDEFINESBYPROPERTIES",
        &format!("{kind}-rel"),
        id,
        &[list(&[el]), r(eq)],
    );
}

/// The wall's elevation in its frame (x along the axis, z up): bottom edge (`base`, empty — the
/// base line) to the top edge, both kept level past the ends, extruded across `half` either side.
fn elevation_solid(
    c: &mut Ctx,
    top: &[(f64, f64)],
    base: &[(f64, f64)],
    length: f64,
    half: f64,
    at: (f64, f64),
    theta: f64,
) -> u32 {
    let reach = length + 2.0 * half;
    let (first, last) = (top[0], top[top.len() - 1]);
    let bot = |u: f64| {
        if base.is_empty() {
            0.0
        } else {
            ddc_geom::top::height_at(base, u)
        }
    };
    let mut ring = vec![(-reach, bot(-reach))];
    ring.extend(base.iter().copied());
    ring.push((length + reach, bot(length + reach)));
    ring.push((length + reach, last.1));
    // zero heights (no body past an end) stay a hair above the base so the outline is simple
    ring.extend(top.iter().rev().map(|p| (p.0, p.1.max(bot(p.0) + 1e-4))));
    ring.push((-reach, first.1.max(bot(-reach) + 1e-4)));
    ring.dedup();
    let mut pts: Vec<u32> = ring.iter().map(|q| c.point2(q.0, q.1)).collect();
    pts.push(pts[0]);
    let poly = c.s.add("IFCPOLYLINE", &[list(&pts)]);
    let prof = c.s.add(
        "IFCARBITRARYCLOSEDPROFILEDEF",
        &[s(".AREA."), s(NONE), r(poly)],
    );
    // local z (extrusion) = -y of the wall frame, local x = x, so local y = up
    // (a frame turned by `theta` about its origin `at`, for a sector of an arc wall)
    let (sn, cs) = theta.sin_cos();
    let o = c.point3(at.0 - sn * half, at.1 + cs * half, 0.0);
    let zd = c.s.add("IFCDIRECTION", &[reals(&[sn, -cs, 0.0])]);
    let xd = c.s.add("IFCDIRECTION", &[reals(&[cs, sn, 0.0])]);
    let ax = c.s.add("IFCAXIS2PLACEMENT3D", &[r(o), r(zd), r(xd)]);
    c.s.add(
        "IFCEXTRUDEDAREASOLID",
        &[r(prof), r(ax), r(c.dir_z), real(2.0 * half)],
    )
}

/// Closed polyline through plan points in the wall frame.
fn local_polyline(c: &mut Ctx, ring: &[V2], loc: &dyn Fn(V2) -> (f64, f64)) -> u32 {
    let mut pts: Vec<u32> = ring
        .iter()
        .map(|&p| {
            let q = loc(p);
            c.point2(q.0, q.1)
        })
        .collect();
    pts.push(pts[0]);
    c.s.add("IFCPOLYLINE", &[list(&pts)])
}

/// A ring of the wall's elevation (u, z) as a closed polyline.
fn elevation_ring(c: &mut Ctx, ring: &[(f64, f64)]) -> u32 {
    let mut pts: Vec<u32> = ring.iter().map(|q| c.point2(q.0, q.1)).collect();
    pts.push(pts[0]);
    c.s.add("IFCPOLYLINE", &[list(&pts)])
}

/// An outline drawn in the wall's elevation, with its holes, extruded across y1 down to y0.
fn elevation_prism(c: &mut Ctx, outer: &[(f64, f64)], holes: &[Vec<(f64, f64)>], y0: f64, y1: f64) -> u32 {
    let outer = elevation_ring(c, outer);
    let inner: Vec<u32> = holes.iter().map(|h| elevation_ring(c, h)).collect();
    let prof = if inner.is_empty() {
        c.s.add("IFCARBITRARYCLOSEDPROFILEDEF", &[s(".AREA."), s(NONE), r(outer)])
    } else {
        c.s.add(
            "IFCARBITRARYPROFILEDEFWITHVOIDS",
            &[s(".AREA."), s(NONE), r(outer), list(&inner)],
        )
    };
    // local z (extrusion) = -y of the wall frame, local x = x, so local y = up
    let o = c.point3(0.0, y1, 0.0);
    let zd = c.s.add("IFCDIRECTION", &[reals(&[0.0, -1.0, 0.0])]);
    let xd = c.s.add("IFCDIRECTION", &[reals(&[1.0, 0.0, 0.0])]);
    let ax = c.s.add("IFCAXIS2PLACEMENT3D", &[r(o), r(zd), r(xd)]);
    c.s.add("IFCEXTRUDEDAREASOLID", &[r(prof), r(ax), r(c.dir_z), real(y1 - y0)])
}

/// `body` over the plan `ring` less the prisms that reach it. The wall frame has its origin at
/// `a` on the height `base`, its x along `d` and its y along `n`.
fn carve<'a>(
    c: &mut Ctx,
    mut body: u32,
    ring: &[V2],
    cuts: impl Iterator<Item = &'a ddc_geom::crossing::Cut>,
    base: f64,
    a: V2,
    (d, n): (V2, V2),
) -> u32 {
    let loc = |p: V2| ((p - a).dot(d), (p - a).dot(n));
    for cut in cuts {
        let shared = ddc_geom::poly::clip_convex(ring, &cut.ring);
        if shared.len() < 3 || ddc_geom::poly::area(&shared).abs() < 1e-9 {
            continue;
        }
        let ends = |p: &ddc_geom::crossing::Plane| {
            cut.ring.iter().map(|&v| p.at(v) - base).fold((f64::MAX, f64::MIN), |m, z| (m.0.min(z), m.1.max(z)))
        };
        let (z0, z1) = (ends(&cut.lo).0, ends(&cut.hi).1);
        let poly = local_polyline(c, &cut.ring, &loc);
        let prof = c.s.add("IFCARBITRARYCLOSEDPROFILEDEF", &[s(".AREA."), s(NONE), r(poly)]);
        let o3 = c.point3(0.0, 0.0, z0);
        let sax = c.axis3(o3, None);
        let mut prism = c.s.add("IFCEXTRUDEDAREASOLID", &[r(prof), r(sax), r(c.dir_z), real(z1 - z0)]);
        // a sloping end: the half space past it, on the side of the upward normal for the top
        for (p, side) in [(&cut.lo, ".T."), (&cut.hi, ".F.")] {
            if p.is_flat() {
                continue;
            }
            let (gx, gy) = (p.x * d.x + p.y * d.y, p.x * n.x + p.y * n.y);
            let l = (gx * gx + gy * gy + 1.0).sqrt();
            let k = (gx * gx + 1.0).sqrt();
            let o = c.point3(0.0, 0.0, p.at(a) - base);
            let zd = c.s.add("IFCDIRECTION", &[reals(&[-gx / l, -gy / l, 1.0 / l])]);
            let xd = c.s.add("IFCDIRECTION", &[reals(&[1.0 / k, 0.0, gx / k])]);
            let ax = c.s.add("IFCAXIS2PLACEMENT3D", &[r(o), r(zd), r(xd)]);
            let plane = c.s.add("IFCPLANE", &[r(ax)]);
            let half = c.s.add("IFCHALFSPACESOLID", &[r(plane), s(side)]);
            prism = c.s.add("IFCBOOLEANRESULT", &[s(".DIFFERENCE."), r(prism), r(half)]);
        }
        body = c.s.add("IFCBOOLEANRESULT", &[s(".DIFFERENCE."), r(body), r(prism)]);
    }
    body
}

/// The part of `ring` with (p - o) . d >= 0.
fn clip_half(ring: &[V2], o: V2, d: V2) -> Vec<V2> {
    let f = |p: V2| (p - o).dot(d);
    let mut out = vec![];
    for i in 0..ring.len() {
        let (p, q) = (ring[i], ring[(i + 1) % ring.len()]);
        let (fp, fq) = (f(p), f(q));
        if fp >= 0.0 {
            out.push(p);
        }
        if (fp >= 0.0) != (fq >= 0.0) {
            out.push(p + (q - p) * (fp / (fp - fq)));
        }
    }
    out
}

fn swept(c: &mut Ctx, g: &Geo, prof: u32, dir: u32, depth: f64) -> u32 {
    let o3 = c.point3(0.0, 0.0, 0.0);
    let sax = c.axis3(o3, None);
    let sol = c.s.add(
        "IFCEXTRUDEDAREASOLID",
        &[r(prof), r(sax), r(dir), real(depth)],
    );
    let body = c.s.add(
        "IFCSHAPEREPRESENTATION",
        &[
            r(g.body_ctx),
            text("Body"),
            text("SweptSolid"),
            list(&[sol]),
        ],
    );
    c.s.add(
        "IFCPRODUCTDEFINITIONSHAPE",
        &[s(NONE), s(NONE), list(&[body])],
    )
}

/// The file the slab came from states one of these thicknesses as its `Depth`.
fn states_thickness_as_depth(sql: &rusqlite::Connection, id: i64, thick: [f64; 2]) -> Result<bool, String> {
    const Q: &str = "SELECT EXISTS(SELECT 1 FROM prop WHERE kind='slab' AND ref=?1
        AND key IN ('Qto_SlabBaseQuantities.Depth','BaseQuantities.Depth')
        AND MIN(ABS(value-?2),ABS(value-?3))<=0.001)";
    let mut st = sql.prepare_cached(Q).or_else(db)?;
    st.query_row((id, thick[0], thick[1]), |x| x.get(0)).or_else(db)
}

/// Slabs of a level: one extrusion down from the top face, layer set usage along -Z.
fn slabs(
    c: &mut Ctx,
    model: &Model,
    level: i64,
    g: &Geo,
    sets: &BTreeMap<i64, (u32, f64)>,
    out: &mut Vec<u32>,
) -> Result<(), String> {
    let sql = model.sql();
    let rows: Vec<(i64, i64, f64)> = {
        let mut st = sql
            .prepare("SELECT id,stype,offset FROM slab WHERE level=?1 ORDER BY id")
            .or_else(db)?;
        let rows = st
            .query_map([level], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?)))
            .or_else(db)?;
        rows.collect::<Result<_, _>>().or_else(db)?
    };
    for (id, stype, offset) in rows {
        let &(set, total) = sets.get(&stype).ok_or("slab type missing")?;
        // plan after shaft and opening cut-outs: holes and notches go in the profile; several pieces
        // (a cut across) — as a mesh body
        let pieces = model.slab_cut_pieces(id).map_err(|e| e.to_string())?;
        let rings: Vec<Vec<(f64, f64)>> = match pieces.as_slice() {
            [(o, hs)] => std::iter::once(o.clone())
                .chain(hs.iter().cloned())
                .collect(),
            _ => model.slab_rings(id).map_err(|e| e.to_string())?,
        };
        if rings.is_empty() || !offset.is_finite() {
            return Err(format!("slab {id}: bad boundary or offset"));
        }
        let slope = model
            .slab_slope(id)
            .map_err(|e| e.to_string())?
            .filter(|p| !p.is_flat());
        let shaped = model.slab_shape(id).map_err(|e| e.to_string())?.is_some() || pieces.len() > 1;
        let (spl, pds) = match slope {
            // shape (points, separation lines): the body is a top/bottom mesh
            _ if shaped => {
                let m = model.slab_mesh(id).map_err(|e| e.to_string())?;
                let elev: f64 = sql
                    .query_row("SELECT elevation FROM level WHERE id=?1", [level], |x| {
                        x.get(0)
                    })
                    .map_err(|e| e.to_string())?;
                let p = c.point3(0.0, 0.0, 0.0);
                let ax = c.axis3(p, None);
                let spl = c.placement(Some(g.storey_pl), ax);
                (spl, mep::body(c, g, &m, elev))
            }
            None => {
                let p = c.point3(0.0, 0.0, offset);
                let ax = c.axis3(p, None);
                let spl = c.placement(Some(g.storey_pl), ax);
                let prof = profile_def(c, &rings, (0.0, 0.0));
                (spl, swept(c, g, prof, g.dir_down, total))
            }
            Some(pl) => {
                // local XY = the sloped top through p0; extruded straight down by the thickness
                let z = ddc_geom::v3(-pl.gx, -pl.gy, 1.0).normalized();
                let x = ddc_geom::v3(1.0, 0.0, pl.gx).normalized();
                let y = z.cross(x);
                let o = ddc_geom::v3(pl.p0.x, pl.p0.y, offset);
                let local: Vec<Vec<(f64, f64)>> = rings
                    .iter()
                    .map(|ring| {
                        ring.iter()
                            .map(|&(px, py)| {
                                let q = ddc_geom::v3(px, py, offset + pl.rise(v2(px, py))) - o;
                                (q.dot(x), q.dot(y))
                            })
                            .collect()
                    })
                    .collect();
                let p = c.point3(o.x, o.y, o.z);
                let (zd, xd) = (dir3(c, z), dir3(c, x));
                let ax = c.s.add("IFCAXIS2PLACEMENT3D", &[r(p), r(zd), r(xd)]);
                let spl = c.placement(Some(g.storey_pl), ax);
                let prof = profile_def(c, &local, (0.0, 0.0));
                let down = c.s.add("IFCDIRECTION", &[reals(&[-x.z, -y.z, -z.z])]);
                (spl, swept(c, g, prof, down, total))
            }
        };
        // a slab on the lowest level lies on the ground
        let ground: bool = sql
            .query_row(
                "SELECT elevation <= (SELECT MIN(elevation) FROM level) FROM level WHERE id=?1",
                [level],
                |x| x.get(0),
            )
            .unwrap_or(false);
        let slab = c.rooted(
            "IFCSLAB",
            "slab",
            id,
            &labelled(sql, "Floor", "slab_type", stype, id),
            &[s(NONE), r(spl), r(pds), s(NONE), s(if ground { ".BASESLAB." } else { ".FLOOR." })],
        );
        let usage = c.s.add(
            "IFCMATERIALLAYERSETUSAGE",
            &[r(set), s(".AXIS3."), s(".NEGATIVE."), real(0.0), s(NONE)],
        );
        c.rel(
            "IFCRELASSOCIATESMATERIAL",
            "slab-mat",
            id,
            &[list(&[slab]), r(usage)],
        );
        let q = model.slab_quantities(id).map_err(|e| e.to_string())?;
        let net_area = q.first().map_or(0.0, |l| l.area);
        let surface = q.first().map_or(0.0, |l| l.surface_area);
        let takeoff: f64 = q.iter().map(|l| l.volume).sum();
        let loose = c.loose.get(&("slab", id)).copied().unwrap_or(0.0);
        let net_vol = takeoff + loose;
        let gross = ring_area(&rings[0]);
        // the set gives Length and Depth to rectangular slabs only, measured on the face, not in plan
        let face: Vec<ddc_geom::V3> = rings[0]
            .iter()
            .map(|&(x, y)| ddc_geom::v3(x, y, slope.as_ref().map_or(0.0, |pl| pl.rise(v2(x, y)))))
            .collect();
        // `total` of a sloped slab is upright, a file may state the thickness square to the face
        let square = slope.as_ref().map_or(total, |pl| total / (1.0 + pl.gx * pl.gx + pl.gy * pl.gy).sqrt());
        let thick_depth = states_thickness_as_depth(sql, id, [total, square])?;
        if thick_depth {
            c.thick_depths.insert(id);
        }
        let sides = if shaped || thick_depth { None } else { rect_sides(&face) };
        if let (None, Some(near)) = (sides, near_rect(&face)) {
            c.near_rects.insert(("slab".to_string(), id), near);
        }
        let mut ql = vec![("Width", 0, total)];
        if let Some((long, short)) = sides {
            ql.extend([("Length", 0, long), ("Depth", 0, short)]);
        }
        ql.extend([
            ("Perimeter", 0, ring_len(&rings[0])),
            ("GrossArea", 1, gross),
            ("NetArea", 1, net_area),
            ("GrossVolume", 2, gross * total),
            ("NetVolume", 2, net_vol),
        ]);
        qto(c, g, "slab-qto", id, "Qto_SlabBaseQuantities", slab, &ql);
        takeoff_volume(c, ("takeoff-slab", id), slab, g.units[2], loose, takeoff);
        // plan (projected) area above; the sloped top/bottom face area as its own quantity
        let sl = [("PlanArea", 1, net_area), ("SurfaceArea", 1, surface)];
        qto(
            c,
            g,
            "slab-surface-qto",
            id,
            "DDC_SlabSurfaceQuantities",
            slab,
            &sl,
        );
        out.push(slab);
    }
    Ok(())
}

/// Triangulated face set of `m`, its points mapped by `f` into the placement frame.
fn face_set(
    c: &mut Ctx,
    m: &ddc_geom::mesh::Mesh,
    f: impl Fn(ddc_geom::V3) -> (f64, f64, f64),
) -> u32 {
    let coords = m
        .positions
        .iter()
        .map(|p| {
            let (x, y, z) = f(*p);
            reals(&[x, y, z])
        })
        .collect::<Vec<_>>()
        .join(",");
    let pts = c.s.add("IFCCARTESIANPOINTLIST3D", &[format!("({coords})"), s(NONE)]);
    let idx = m
        .triangles
        .iter()
        .map(|t| format!("({},{},{})", t[0] + 1, t[1] + 1, t[2] + 1))
        .collect::<Vec<_>>()
        .join(",");
    c.s.add(
        "IFCTRIANGULATEDFACESET",
        &[r(pts), s(NONE), s(".T."), format!("({idx})"), s(NONE)],
    )
}

/// Body items of a leaning or tapered wall in its frame (x along the axis, y its left normal):
/// one oblique extrusion per layer piece when every top footprint is the base moved by the
/// lean (exact), else each piece lofted base→top as a face set. Returns the representation type.
fn lean_body(
    c: &mut Ctx,
    (st, bulge): (&Strip, f64),
    l: &Lean,
    base: &[Vec<BulgeRing>],
    (top, lines): (Option<&Vec<Vec<BulgeRing>>>, &[Vec<(f64, f64)>]),
    loc: &dyn Fn(V2) -> (f64, f64),
    (out, measure): (&mut Vec<u32>, &mut Option<super::wall_body::Measure>),
) -> &'static str {
    use ddc_geom::wall_lean::{cut_tops, is_mapped, loft, paired_polygons, top_bulge_ring};
    let mut pieces = vec![];
    for (li, rings) in base.iter().enumerate() {
        let tl = top.and_then(|t| t.get(li)).filter(|t| t.len() == rings.len());
        for (k, ring) in rings.iter().enumerate() {
            let t = top_bulge_ring(st, bulge, l, ring, tl.map(|t| &t[k]));
            pieces.push((li, paired_polygons(ring, &t, CHORD_SAG)));
        }
    }
    // an oblique extrusion is the lean of a straight wall only (an arc's faces are cones)
    let exact = bulge == 0.0
        && l.top_scale == 1.0
        && lines.is_empty()
        && pieces.iter().all(|(_, (b, t))| is_mapped(st, 0.0, l, b, t, 1e-9));
    if exact {
        let (sn, cs) = l.angle.sin_cos();
        let dir = c.s.add("IFCDIRECTION", &[reals(&[0.0, sn, cs])]);
        for (_, (b, _)) in &pieces {
            let mut pts: Vec<u32> = b
                .iter()
                .map(|q| {
                    let (x, y) = loc(*q);
                    c.point2(x, y)
                })
                .collect();
            pts.push(pts[0]);
            let poly = c.s.add("IFCPOLYLINE", &[list(&pts)]);
            let prof = c.s.add(
                "IFCARBITRARYCLOSEDPROFILEDEF",
                &[s(".AREA."), s(NONE), r(poly)],
            );
            let o3 = c.point3(0.0, 0.0, 0.0);
            let sax = c.axis3(o3, None);
            out.push(c.s.add(
                "IFCEXTRUDEDAREASOLID",
                &[r(prof), r(sax), r(dir), real(st.height / cs)],
            ));
        }
        return "SweptSolid";
    }
    // in the wall frame the base is at 0; a roof cuts the pieces by the top line of their layer
    let whole = pieces.iter().map(|(li, (b, t))| (*li, loft(b, t, 0.0, st.height))).collect();
    let cut = cut_tops(&Strip { base: 0.0, ..st.clone() }, whole, lines, Tol::default());
    let at = |p: &ddc_geom::V3| {
        let (x, y) = loc(v2(p.x, p.y));
        [x, y, p.z]
    };
    *measure = super::wall_body::measure(cut.iter().flat_map(|(_, m)| m.triangles.iter().map(move |t| t.map(|k| at(&m.positions[k as usize])))));
    for (_, m) in cut {
        out.push(face_set(c, &m, |p| {
            let (x, y) = loc(v2(p.x, p.y));
            (x, y, p.z)
        }));
    }
    "Tessellation"
}

/// Direction entity for a unit vector.
fn dir3(c: &mut Ctx, v: ddc_geom::V3) -> u32 {
    c.s.add("IFCDIRECTION", &[reals(&[v.x, v.y, v.z])])
}

/// Body: one extrusion of `prof` (in the local XY of the frame at `o`, local Z = `z`, local X =
/// `x`) by `depth` along local Z.
fn part_body(
    c: &mut Ctx,
    g: &Geo,
    o: ddc_geom::V3,
    z: ddc_geom::V3,
    x: ddc_geom::V3,
    prof: u32,
    depth: f64,
) -> (u32, u32) {
    let p = c.point3(o.x, o.y, o.z);
    let (zd, xd) = (dir3(c, z), dir3(c, x));
    let ax = c.s.add("IFCAXIS2PLACEMENT3D", &[r(p), r(zd), r(xd)]);
    let pl = c.placement(Some(g.storey_pl), ax);
    let o3 = c.point3(0.0, 0.0, 0.0);
    let sax = c.axis3(o3, None);
    let sol = c.s.add(
        "IFCEXTRUDEDAREASOLID",
        &[r(prof), r(sax), r(c.dir_z), real(depth)],
    );
    let body = c.s.add(
        "IFCSHAPEREPRESENTATION",
        &[
            r(g.body_ctx),
            text("Body"),
            text("SweptSolid"),
            list(&[sol]),
        ],
    );
    let pds = c.s.add(
        "IFCPRODUCTDEFINITIONSHAPE",
        &[s(NONE), s(NONE), list(&[body])],
    );
    (pl, pds)
}

/// Rectangle `w × h` with its local origin at (`cx`, 0).
fn rect_prof(c: &mut Ctx, cx: f64, w: f64, h: f64) -> u32 {
    let p2 = c.point2(cx, 0.0);
    let pos2 = c.s.add("IFCAXIS2PLACEMENT2D", &[r(p2), s(NONE)]);
    c.s.add(
        "IFCRECTANGLEPROFILEDEF",
        &[s(".AREA."), s(NONE), r(pos2), real(w), real(h)],
    )
}

/// Plan outline of a piece `len` long and `t` thick whose ends run `k` along it per unit across.
fn leaning_prof(c: &mut Ctx, len: f64, t: f64, k: [f64; 2]) -> u32 {
    let y = t / 2.0;
    let mut pts: Vec<u32> = [(-k[0] * y, -y), (len - k[1] * y, -y), (len + k[1] * y, y), (k[0] * y, y)]
        .iter()
        .map(|p| c.point2(p.0, p.1))
        .collect();
    pts.push(pts[0]);
    let poly = c.s.add("IFCPOLYLINE", &[list(&pts)]);
    c.s.add("IFCARBITRARYCLOSEDPROFILEDEF", &[s(".AREA."), s(NONE), r(poly)])
}

/// Curtain walls of a level: IfcCurtainWall (axis only) aggregating one IfcPlate / IfcDoor /
/// IfcWindow per non-empty cell and one IfcMember per mullion segment, all in storey
/// coordinates; quantities from the model's layout.
fn curtain_walls(
    c: &mut Ctx,
    model: &Model,
    level: i64,
    elev: f64,
    g: &Geo,
    axis_ctx: u32,
    out: &mut Vec<u32>,
) -> Result<(), String> {
    use ddc_geom::curtain::Section;
    use ddc_model::PanelKind;
    let ids: Vec<i64> = {
        let mut st = model
            .sql()
            .prepare("SELECT id FROM curtain_wall WHERE level=?1 ORDER BY id")
            .or_else(db)?;
        let rows = st.query_map([level], |x| x.get(0)).or_else(db)?;
        rows.collect::<Result<_, _>>().or_else(db)?
    };
    let up = ddc_geom::v3(0.0, 0.0, 1.0);
    let dn = |p: ddc_geom::V3| ddc_geom::v3(p.x, p.y, p.z - elev);
    for id in ids {
        let l = model.curtain_layout(id).map_err(|e| e.to_string())?;
        let sp = &l.spec;
        let (a, b) = (v2(sp.a.0, sp.a.1), v2(sp.b.0, sp.b.1));
        let len = (b - a).len();
        let d = (b - a) * (1.0 / len);
        let n = v2(-d.y, d.x);
        let loc = |p: V2| ((p - a).dot(d), (p - a).dot(n));
        let p = c.point3(a.x, a.y, sp.base_offset);
        let xd = c.s.add("IFCDIRECTION", &[reals(&[d.x, d.y, 0.0])]);
        let ax = c.axis3(p, Some(xd));
        let cpl = c.placement(Some(g.storey_pl), ax);
        let line = if sp.bulge != 0.0 {
            let arc = ArcAxis::new(a, b, sp.bulge, Tol::default())
                .map_err(|e| format!("curtain wall {id}: arc {e:?}"))?;
            let (cx, cy) = loc(arc.center);
            let cp = c.point2(cx, cy);
            let cpos = c.s.add("IFCAXIS2PLACEMENT2D", &[r(cp), s(NONE)]);
            let circle = c.s.add("IFCCIRCLE", &[r(cpos), real(arc.radius)]);
            let (p0, p1) = (c.point2(0.0, 0.0), c.point2(len, 0.0));
            let sense = if arc.sweep > 0.0 { ".T." } else { ".F." };
            c.s.add(
                "IFCTRIMMEDCURVE",
                &[
                    r(circle),
                    list(&[p0]),
                    list(&[p1]),
                    s(sense),
                    s(".CARTESIAN."),
                ],
            )
        } else {
            let (p0, p1) = (c.point2(0.0, 0.0), c.point2(len, 0.0));
            c.s.add("IFCPOLYLINE", &[list(&[p0, p1])])
        };
        let axis = c.s.add(
            "IFCSHAPEREPRESENTATION",
            &[r(axis_ctx), text("Axis"), text("Curve2D"), list(&[line])],
        );
        let pds = c.s.add(
            "IFCPRODUCTDEFINITIONSHAPE",
            &[s(NONE), s(NONE), list(&[axis])],
        );
        let cw = c.rooted(
            "IFCCURTAINWALL",
            "curtain",
            id,
            &sp.name,
            &[s(NONE), r(cpl), r(pds), s(NONE), s(NONE)],
        );
        let mut parts = vec![];
        let (whole, taken) = l.joined();
        for (k, (cell, panel)) in l.layout.cells.iter().zip(&l.panels).enumerate() {
            if panel.kind == PanelKind::Empty || taken.contains(&k) {
                continue;
            }
            let cell = whole.get(&k).unwrap_or(cell);
            // GlobalId from (wall, cell i, j): stable across exports, no id arithmetic overlap
            let cell_kind = |kind: &str| format!("{kind}:{}:{}", cell.i, cell.j);
            let along = cell.net[1] - cell.net[0];
            let w = along.len();
            let h = cell.net[3].z - cell.net[0].z;
            if w <= 1e-9 || h <= 1e-9 {
                continue;
            }
            let side = along * (1.0 / w);
            let t = 0.025;
            let door = panel.kind == PanelKind::Door;
            // doors/windows: local X runs against the axis when they open to its right
            let flip = (door || panel.kind == PanelKind::Window) && panel.swing_side;
            let (o, x, cx) = if flip {
                (dn(cell.net[1]), -side, w / 2.0)
            } else {
                (dn(cell.net[0]), side, w / 2.0)
            };
            let clipped = (cell.net_area - w * h).abs() > 1e-12;
            if clipped && cell.net_area <= 1e-12 {
                continue;
            }
            let (ppl, pds) = if clipped {
                // panel (door/window too) under a sloped top: its outline in the wall plane,
                // extruded across it, as in the mesh
                let nrm = up.cross(side);
                let base = cell.corners[0] - up * (cell.corners[0].z - l.z0);
                let mut pts: Vec<u32> = cell.outline.iter().map(|q| c.point2(q.0, q.1)).collect();
                pts.push(pts[0]);
                let poly = c.s.add("IFCPOLYLINE", &[list(&pts)]);
                let prof = c.s.add(
                    "IFCARBITRARYCLOSEDPROFILEDEF",
                    &[s(".AREA."), s(NONE), r(poly)],
                );
                part_body(c, g, dn(base + nrm * (t / 2.0)), -nrm, side, prof, t)
            } else if cell.skew == [0.0; 2] {
                let prof = rect_prof(c, cx, w, t);
                part_body(c, g, o, up, x, prof, h)
            } else {
                // on a curve the ends lean onto the mullion faces; seen from the other end they swap
                let [k0, k1] = cell.skew;
                let prof = leaning_prof(c, w, t, if flip { [k1, k0] } else { [k0, k1] });
                part_body(c, g, o, up, x, prof, h)
            };
            let label = if panel.name.is_empty() {
                format!("Panel {}-{}", cell.i, cell.j)
            } else {
                panel.name.clone()
            };
            let ent = match panel.kind {
                PanelKind::Door | PanelKind::Window => {
                    let op = match (door, panel.swing_side == panel.swing_hinge) {
                        (false, _) => NONE,
                        (true, true) => ".SINGLE_SWING_LEFT.",
                        (true, false) => ".SINGLE_SWING_RIGHT.",
                    };
                    let (ty, kind, pre) = if door {
                        ("IFCDOOR", "curtain-door", ".DOOR.")
                    } else {
                        ("IFCWINDOW", "curtain-window", ".WINDOW.")
                    };
                    // an L-shaped door is written cell by cell: the tag holds its parts together
                    let tag = l.merged.iter().find(|g| g.contains(&k) && !whole.contains_key(&g[0]));
                    let tag = tag.map_or_else(
                        || NONE.to_string(),
                        |g| text(&format!("{MERGED_TAG}{}:{}", l.layout.cells[g[0]].i, l.layout.cells[g[0]].j)),
                    );
                    c.rooted(
                        ty,
                        &cell_kind(kind),
                        id,
                        &label,
                        &[
                            s(NONE),
                            r(ppl),
                            r(pds),
                            tag,
                            real(h),
                            real(w),
                            s(pre),
                            s(op),
                            s(NONE),
                        ],
                    )
                }
                _ => {
                    let desc = if panel.kind == PanelKind::Solid {
                        "solid"
                    } else {
                        "glazed"
                    };
                    let pid = c.g.get(&cell_kind("curtain-plate"), id);
                    let mut a = vec![pid, NONE.into(), text(&label), text(desc)];
                    a.extend_from_slice(&[s(NONE), r(ppl), r(pds), s(NONE), s(".CURTAIN_PANEL.")]);
                    c.s.add("IFCPLATE", &a)
                }
            };
            let ql = [
                ("Width", 0, w),
                ("Height", 0, h),
                ("Area", 1, cell.net_area),
            ];
            qto(
                c,
                g,
                &cell_kind("curtain-panel-qto"),
                id,
                "Qto_PlateBaseQuantities",
                ent,
                &ql,
            );
            parts.push(ent);
        }
        for bar in &l.layout.bars {
            let sec = bar.section;
            let prof = match sec {
                Section::None => continue,
                Section::Rect { w, d } => rect_prof(c, 0.0, w, d),
                Section::Circle { d } => {
                    let p2 = c.point2(0.0, 0.0);
                    let pos2 = c.s.add("IFCAXIS2PLACEMENT2D", &[r(p2), s(NONE)]);
                    c.s.add(
                        "IFCCIRCLEPROFILEDEF",
                        &[s(".AREA."), s(NONE), r(pos2), real(d / 2.0)],
                    )
                }
            };
            let dir = bar.b - bar.a;
            let blen = dir.len();
            if blen <= 1e-9 {
                continue;
            }
            let z = dir * (1.0 / blen);
            let x = bar.normal.cross(z).normalized();
            let o = dn(bar.a + bar.inward * (sec.width() / 2.0));
            let (mpl, pds) = match sec {
                Section::Rect { w, d } if bar.skew != [0.0; 2] => {
                    let prof = leaning_prof(c, blen, d, bar.skew);
                    part_body(c, g, o - up * (w / 2.0), up, z, prof, w)
                }
                _ => part_body(c, g, o, z, x, prof, blen),
            };
            let bar_kind = |kind: &str| {
                let dir = if bar.vertical { 'v' } else { 'h' };
                format!("{kind}:{dir}:{}:{}", bar.line, bar.seg)
            };
            let mid = c.g.get(&bar_kind("curtain-member"), id);
            let mut a = vec![
                mid,
                NONE.into(),
                text(if bar.vertical { "Mullion" } else { "Transom" }),
                text(if bar.border { "border" } else { "interior" }),
            ];
            a.extend_from_slice(&[s(NONE), r(mpl), r(pds), s(NONE), s(".MULLION.")]);
            let m = c.s.add("IFCMEMBER", &a);
            qto(
                c,
                g,
                &bar_kind("curtain-member-qto"),
                id,
                "Qto_MemberBaseQuantities",
                m,
                &[("Length", 0, blen)],
            );
            parts.push(m);
        }
        if !parts.is_empty() {
            c.rel(
                "IFCRELAGGREGATES",
                "agg-curtain",
                id,
                &[r(cw), list(&parts)],
            );
        }
        let q = l.quantities();
        let ql = [
            ("Length", 0, ddc_geom::arc::axis_length(a, b, sp.bulge)),
            ("Height", 0, sp.height),
            ("GrossSideArea", 1, q.gross_area),
            ("NetSideArea", 1, q.glass_area),
        ];
        qto(
            c,
            g,
            "curtain-qto",
            id,
            "Qto_CurtainWallQuantities",
            cw,
            &ql,
        );
        out.push(cw);
    }
    Ok(())
}

/// The editor's `room_open` and `room_unplaced` checks: such a room has no body and no area.
/// Read once per export; the checks look at the whole model.
fn open_rooms(model: &Model) -> std::collections::BTreeSet<i64> {
    use ddc_model::checks::{run_all, CheckScope};
    run_all(model, Some(&["room_open", "room_unplaced"]), &CheckScope::All, usize::MAX)
        .unwrap_or_default()
        .iter()
        .flat_map(|f| f.elements.iter().filter(|e| e.0 == "room").map(|e| e.1))
        .collect()
}

/// Rooms of a level as IfcSpace placed at the room point; enclosed rooms get a body.
fn spaces(
    c: &mut Ctx,
    model: &Model,
    level: i64,
    g: &Geo,
    wall_ent: &BTreeMap<i64, u32>,
    wall_ext: &BTreeMap<i64, bool>,
    seps: &BTreeMap<i64, u32>,
    room_spaces: &mut BTreeMap<i64, u32>,
    open: &std::collections::BTreeSet<i64>,
) -> Result<Vec<u32>, String> {
    type Row = (i64, String, String, f64, f64, f64);
    let rows: Vec<Row> = {
        let mut st = model
            .sql()
            .prepare("SELECT id,name,number,px,py,height FROM room WHERE level=?1 ORDER BY id")
            .or_else(db)?;
        let rows = st
            .query_map([level], |x| {
                Ok((
                    x.get(0)?,
                    x.get(1)?,
                    x.get(2)?,
                    x.get(3)?,
                    x.get(4)?,
                    x.get(5)?,
                ))
            })
            .or_else(db)?;
        rows.collect::<Result<_, _>>().or_else(db)?
    };
    // the editor's `room_open` and `room_unplaced` checks: such a room has no body and no area
    // the walls and separators of the level are read once for all its rooms
    let sp_bounds = ddc_model::perf::span("ifc.sp.bounds");
    let bounds = model.room_boundaries_on_level(level).map_err(|e| e.to_string())?;
    drop(sp_bounds);
    let under = model.room_bodies(level).map_err(|e| e.to_string())?;
    let gross = model.room_gross_areas(level).map_err(|e| e.to_string())?;
    let mut out = vec![];
    for (id, name, number, px, py, h) in rows {
        let q = model.room_quantities(id).map_err(|e| e.to_string())?;
        let p = c.point3(px, py, 0.0);
        let ax = c.axis3(p, None);
        let spl = c.placement(Some(g.storey_pl), ax);
        if open.contains(&id) {
            c.g.warnings.push(format!(
                "room {id} ({name}): not enclosed, exported as an IfcSpace without a body and area"
            ));
        }
        let pds = match (&q, under.get(&id)) {
            // a roof lowers the room: the body its volume is measured from
            (Some(_), Some(Some(m))) => {
                let mut m = m.clone();
                m.positions.iter_mut().for_each(|p| (p.x, p.y) = (p.x - px, p.y - py));
                r(structure::body(c, g, &m, 0.0))
            }
            (Some(q), None) => {
                let prof = profile_def(c, &q.rings, (px, py));
                r(swept(c, g, prof, c.dir_z, h))
            }
            _ => s(NONE),
        };
        let sp = c.rooted(
            "IFCSPACE",
            "space",
            id,
            &number,
            &[
                s(NONE),
                r(spl),
                pds,
                text(&name),
                s(".ELEMENT."),
                s(".SPACE."),
                s(NONE),
            ],
        );
        let mut ql = vec![("Height", 0, h)];
        if let Some(q) = q {
            let (area, volume) = gross.get(&id).map_or((q.area, q.volume), |&a| (a, q.volume * a / q.area));
            ql.extend([
                ("GrossPerimeter", 0, q.perimeter),
                ("NetPerimeter", 0, q.perimeter),
                ("GrossFloorArea", 1, area),
                ("NetFloorArea", 1, q.area),
                ("GrossVolume", 2, volume),
                ("NetVolume", 2, q.volume),
            ]);
            c.room_rings.insert(id, q.rings);
        }
        qto(c, g, "space-qto", id, "Qto_SpaceBaseQuantities", sp, &ql);
        if under.contains_key(&id) {
            // the body ends at the roof; the height the room was given comes back from here
            qto(c, g, "space-height-qto", id, "DDC_SpaceQuantities", sp, &[("RoomHeight", 0, h)]);
        }
        // second-level boundaries: bounding walls (physical) and separators (virtual)
        for (k, b) in bounds.get(&id).into_iter().flatten().copied().enumerate() {
            let (el, kind, ext) = match b {
                Boundary::Wall(w) => (
                    wall_ent.get(&w),
                    ".PHYSICAL.",
                    wall_ext.get(&w).copied().unwrap_or(false),
                ),
                Boundary::Sep(x) => (seps.get(&x), ".VIRTUAL.", false),
            };
            if let Some(&el) = el {
                c.rel(
                    "IFCRELSPACEBOUNDARY",
                    "space-boundary",
                    id * 1_000_000 + k as i64,
                    &[r(sp), r(el), s(NONE), s(kind), s(if ext { ".EXTERNAL." } else { ".INTERNAL." })],
                );
            }
        }
        room_spaces.insert(id, sp);
        out.push(sp);
    }
    Ok(out)
}

/// Room separators of a level as IfcVirtualElement with a two-point axis curve in storey
/// coordinates; contained in the storey like walls. Returns separator id -> element.
fn separators(
    c: &mut Ctx,
    model: &Model,
    level: i64,
    g: &Geo,
    axis_ctx: u32,
    elems: &mut Vec<u32>,
) -> Result<BTreeMap<i64, u32>, String> {
    let mut out = BTreeMap::new();
    for (id, sp) in model.room_seps(level).map_err(|e| e.to_string())? {
        let ax = c.axis3(c.origin, None);
        let pl = c.placement(Some(g.storey_pl), ax);
        let (p0, p1) = (c.point2(sp.a.0, sp.a.1), c.point2(sp.b.0, sp.b.1));
        let line = c.s.add("IFCPOLYLINE", &[list(&[p0, p1])]);
        let rep = c.s.add(
            "IFCSHAPEREPRESENTATION",
            &[r(axis_ctx), text("Axis"), text("Curve2D"), list(&[line])],
        );
        let pds = c.s.add(
            "IFCPRODUCTDEFINITIONSHAPE",
            &[s(NONE), s(NONE), list(&[rep])],
        );
        let el = c.rooted(
            "IFCVIRTUALELEMENT",
            "separator",
            id,
            &format!("Room separator {id}"),
            &[s(NONE), r(pl), r(pds), s(NONE), s(NONE)],
        );
        elems.push(el);
        out.insert(id, el);
    }
    Ok(out)
}

pub fn write_ifc_file(model: &Model, path: &Path) -> Result<(), String> {
    ddc_model::fs::write(path, export_ifc(model)?).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ifc::{check_step, validate_ifc};
    use crate::ifc::step::guid;
    use ddc_geom::layered::{join, Strip};
    use ddc_model::{LayerSpec, OpeningSpec, WallSpec};

    fn model() -> Model {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let t = m
            .add_wall_type(
                "ext",
                &[
                    LayerSpec {
                        material: "brick".into(),
                        thickness: 0.2,
                    },
                    LayerSpec {
                        material: "insulation".into(),
                        thickness: 0.1,
                    },
                ],
            )
            .unwrap();
        let pts = [(0., 0.), (6., 0.), (6., 4.), (0., 4.), (0., 0.)];
        let mut first = 0;
        for k in 0..4 {
            let w = m
                .add_wall(&WallSpec {
                    a: pts[k],
                    b: pts[k + 1],
                    level: lv,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: t,
                    offset0: None,
                })
                .unwrap();
            if k == 0 {
                first = w;
            }
        }
        m.add_opening(
            first,
            &OpeningSpec {
                along: 1.5,
                width: 0.9,
                sill: 0.0,
                height: 2.1,
                kind: "door".into(),
            },
        )
        .unwrap();
        m
    }

    fn count(t: &str, name: &str) -> usize {
        t.matches(&format!("={name}(")).count()
    }

    fn net_sum(t: &str) -> f64 {
        t.lines()
            .filter(|l| l.contains("IFCQUANTITYVOLUME('NetVolume'"))
            .map(|l| l.rsplit(',').nth(1).unwrap().parse::<f64>().unwrap())
            .sum()
    }

    /// A services opening at a slab's edge is exported as a notch in the slab's profile, not as
    /// an opening element, and its net volume is exact.
    #[test]
    fn a_notch_at_the_slab_edge_is_in_the_profile() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let st = m.add_slab_type("floor", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 4.0), (0.0, 4.0)];
        let slab = m.add_slab(&ddc_model::SlabSpec { level: l, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
        let notch = vec![(2.0, 3.8), (2.3, 3.8), (2.3, 4.0), (2.0, 4.0)];
        m.mep_build(&ddc_model::MepBuild { holes: vec![(slab, notch)], ..Default::default() }).unwrap();
        let t = export_ifc(&m).unwrap();
        assert_eq!(count(&t, "IFCOPENINGELEMENT"), 0);
        assert!((net_sum(&t) - (24.0 - 0.06) * 0.2).abs() < 1e-6, "{}", net_sum(&t));
    }

    /// Storey elevations are the model's own levels (the sum of the storey heights below), not
    /// the index times one height: a tall ground level shifts every storey above it.
    #[test]
    fn storey_elevations_follow_the_levels_not_an_index() {
        let mut m = Model::open(":memory:").unwrap();
        for (n, z) in [("L1", 0.0), ("L2", 6.5), ("L3", 10.5)] {
            m.add_level(n, z).unwrap();
        }
        let t = export_ifc(&m).unwrap();
        let elev: Vec<f64> = t
            .lines()
            .filter(|l| l.contains("=IFCBUILDINGSTOREY("))
            .map(|l| l.trim_end_matches(");").rsplit(',').next().unwrap().trim_end_matches('.').parse::<f64>().unwrap())
            .collect();
        assert_eq!(elev.len(), 3, "{t}");
        let k = elev[1] / 6.5;
        assert!(elev[0].abs() < 1e-9);
        assert!((elev[1] - 6.5 * k).abs() < 1e-6 && (elev[2] - 10.5 * k).abs() < 1e-6, "{elev:?}");
        assert!((elev[2] - elev[1] - 4.0 * k).abs() < 1e-6, "an index x height would give equal steps");
    }

    #[test]
    fn four_walls_and_door() {
        let m = model();
        let t = export_ifc(&m).unwrap();
        assert_eq!(count(&t, "IFCWALL"), 4);
        assert_eq!(count(&t, "IFCOPENINGELEMENT"), 1);
        assert_eq!(count(&t, "IFCRELVOIDSELEMENT"), 1);
        assert_eq!(count(&t, "IFCBUILDINGSTOREY"), 1);
        assert_eq!(count(&t, "IFCMATERIALLAYERSETUSAGE"), 4);
        assert!(t.contains("FILE_SCHEMA(('IFC4X3_ADD2'))"));
        let model_vol: f64 = m.material_volumes().unwrap().iter().map(|v| v.1).sum();
        assert!(
            (net_sum(&t) - model_vol).abs() <= 1e-9,
            "{} vs {model_vol}",
            net_sum(&t)
        );
        check_step(&t).unwrap();
    }

    /// `model()` with every wall leaning inward by 7 degrees (and tapered by `top_scale`).
    fn lean_model(top_scale: f64) -> Model {
        let mut m = model();
        let ids: Vec<i64> = {
            let mut q = m.sql().prepare("SELECT id FROM wall ORDER BY id").unwrap();
            let rows = q.query_map([], |x| x.get(0)).unwrap();
            rows.collect::<Result<_, _>>().unwrap()
        };
        for id in ids {
            m.set_wall_lean(id, Lean::new(7f64.to_radians(), top_scale)).unwrap();
        }
        m
    }

    #[test]
    fn leaning_walls_export_exact_and_tapered_ones_tessellated() {
        use crate::ifc::validate::validate_ifc;
        // a free wall leaning only: its top is the base moved by the lean, one oblique extrusion
        let mut one = Model::open(":memory:").unwrap();
        let lv = one.add_level("L1", 0.0).unwrap();
        let ty = one
            .add_wall_type(
                "w",
                &[LayerSpec {
                    material: "brick".into(),
                    thickness: 0.3,
                }],
            )
            .unwrap();
        let w = one
            .add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (6.0, 0.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: ty,
                offset0: None,
            })
            .unwrap();
        one.set_wall_lean(w, Lean::new(7f64.to_radians(), 1.0)).unwrap();
        // cases: (model, the body is one exact oblique extrusion)
        for (m, exact) in [(one, true), (lean_model(1.0), false), (lean_model(0.6), false)] {
            let t = export_ifc(&m).unwrap();
            check_step(&t).unwrap();
            let (sn, cs) = 7f64.to_radians().sin_cos();
            let oblique = format!("=IFCDIRECTION({})", reals(&[0.0, sn, cs]));
            assert!(t.contains(&oblique), "lean direction");
            let sets = count(&t, "IFCTRIANGULATEDFACESET");
            if exact {
                assert_eq!(sets, 0);
                assert!(t.contains(&format!(",{})", real(3.0 / cs))), "oblique depth");
            } else {
                // corners joined at the top: lofted pieces; the door's cutter is the model's
                // box normal to the surface
                assert_eq!(count(&t, "IFCWALL"), 4);
                assert_eq!(count(&t, "IFCOPENINGELEMENT"), 1);
                assert_eq!(count(&t, "IFCDOOR"), 1);
                assert!(sets > 4, "lofted pieces and the cutter");
            }
            let model_vol: f64 = m.material_volumes().unwrap().iter().map(|v| v.1).sum();
            assert!((net_sum(&t) - model_vol).abs() <= 1e-9);
            let rep = validate_ifc(t.as_bytes());
            assert!(rep.is_clean(), "{:?}", rep.errors);
            let opts = IfcOptions {
                schema: IfcSchema::Ifc2x3,
                timestamp: Some("2026-01-01T00:00:00".into()),
                ..Default::default()
            };
            let (old, _) = export_ifc_with(&m, &opts).unwrap();
            assert_eq!(count(&old, "IFCTRIANGULATEDFACESET"), 0);
            let rep = validate_ifc(old.as_bytes());
            assert!(rep.is_clean(), "{:?}", rep.errors);
        }
    }

    fn door_window_model() -> Model {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let t = m
            .add_wall_type(
                "ext",
                &[LayerSpec {
                    material: "brick".into(),
                    thickness: 0.25,
                }],
            )
            .unwrap();
        let mut ids = vec![];
        for y in [0.0, 5.0] {
            ids.push(
                m.add_wall(&WallSpec {
                    a: (0.0, y),
                    b: (8.0, y),
                    level: lv,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: t,
                    offset0: None,
                })
                .unwrap(),
            );
        }
        for (w, kind, along, sill, h) in [(0, "door", 1.0, 0.0, 2.1), (1, "window", 3.0, 0.9, 1.2)]
        {
            m.add_opening(
                ids[w],
                &OpeningSpec {
                    along,
                    width: 1.0,
                    sill,
                    height: h,
                    kind: kind.into(),
                },
            )
            .unwrap();
        }
        m
    }

    #[test]
    fn sloped_curtain_door_is_clipped_like_the_mesh() {
        use ddc_model::{CurtainSpec, GridLines, MullionSection, PanelKind, PanelSpec};
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let sec = MullionSection::Rect { w: 0.05, d: 0.15 };
        let cw = m
            .add_curtain_wall(&CurtainSpec {
                level: lv,
                name: "Gable".into(),
                a: (0.0, 0.0),
                b: (6.0, 0.0),
                bulge: 0.0,
                base_offset: 0.0,
                height: 3.0,
                u: GridLines::Spacing(1.5),
                v: GridLines::Spacing(1.0),
                interior: sec,
                border: sec,
                lines: Default::default(),
                top: vec![(0.0, 2.0), (3.0, 3.0), (6.0, 2.0)],
            })
            .unwrap();
        let door = PanelSpec {
            kind: PanelKind::Door,
            name: "Door".into(),
            swing_side: false,
            swing_hinge: false,
        };
        m.set_curtain_panel(cw, 0, 2, &door).unwrap();
        let l = m.curtain_layout(cw).unwrap();
        let cell = l
            .layout
            .cells
            .iter()
            .find(|c| (c.i, c.j) == (0, 2))
            .unwrap();
        let w = (cell.net[1] - cell.net[0]).len();
        let h = cell.net[3].z - cell.net[0].z;
        assert!(cell.net_area > 1e-6 && cell.net_area < w * h - 1e-6);
        let clipped = l
            .layout
            .cells
            .iter()
            .zip(&l.panels)
            .filter(|(c, p)| {
                p.kind != PanelKind::Empty
                    && c.net_area > 1e-12
                    && (c.net_area - (c.net[1] - c.net[0]).len() * (c.net[3].z - c.net[0].z)).abs()
                        > 1e-12
            })
            .count();
        let t = export_ifc(&m).unwrap();
        assert_eq!(count(&t, "IFCDOOR"), 1);
        assert_eq!(count(&t, "IFCARBITRARYCLOSEDPROFILEDEF"), clipped);
        // door area quantity is the clipped one
        let area = format!("{}", cell.net_area);
        assert!(
            t.lines()
                .any(|l| l.contains("IFCQUANTITYAREA('Area'") && l.contains(&area[..6])),
            "{area}"
        );
    }

    #[test]
    fn a_curtain_door_over_two_cells_is_one_ifc_door() {
        use ddc_model::{CurtainSpec, GridLines, MullionSection, PanelKind, PanelSpec};
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let sec = MullionSection::Rect { w: 0.05, d: 0.15 };
        let cw = m
            .add_curtain_wall(&CurtainSpec {
                level: lv,
                name: "Front".into(),
                a: (0.0, 0.0),
                b: (6.0, 0.0),
                bulge: 0.0,
                base_offset: 0.0,
                height: 3.0,
                u: GridLines::Spacing(2.0),
                v: GridLines::Spacing(1.5),
                interior: sec,
                border: sec,
                lines: Default::default(),
                top: vec![],
            })
            .unwrap();
        let door = PanelSpec { kind: PanelKind::Door, name: "Door".into(), swing_side: false, swing_hinge: false };
        m.set_curtain_panel(cw, 1, 0, &door).unwrap();
        let mut e = ddc_geom::curtain_edit::CurtainEdit::new(
            vec![0.0, 2.0, 4.0, 6.0],
            vec![0.0, 1.5, 3.0],
            sec,
            sec,
        );
        e.remove_segment((false, 1, 1)).unwrap();
        e.set_panel((1, 0), ddc_geom::curtain_edit::PanelType::Door).unwrap();
        m.save_curtain_edit(cw, &e).unwrap();
        let t = export_ifc(&m).unwrap();
        assert_eq!(count(&t, "IFCDOOR"), 1);
        assert_eq!(count(&t, "IFCPLATE"), 4);
    }

    #[test]
    fn door_and_window_fill_openings() {
        let m = door_window_model();
        let t = export_ifc(&m).unwrap();
        assert_eq!(count(&t, "IFCWALL"), 2);
        assert_eq!(count(&t, "IFCDOOR"), 1);
        assert_eq!(count(&t, "IFCWINDOW"), 1);
        assert_eq!(count(&t, "IFCRELFILLSELEMENT"), 2);
        assert_eq!(count(&t, "IFCRELVOIDSELEMENT"), 2);
        assert!(t.contains("IFCRECTANGLEPROFILEDEF(.AREA.,$,#"));
        let depth = format!(",1.,{})", 0.25 + 2.0 * OVERCUT);
        assert!(
            t.matches(&depth).count() >= 2,
            "opening depth must exceed wall thickness"
        );
        assert!(t.contains("Qto_DoorBaseQuantities"));
        assert!(t.contains("Qto_WindowBaseQuantities"));
        let areas: Vec<&str> = t
            .lines()
            .filter(|l| l.contains("IFCQUANTITYAREA('Area'"))
            .collect();
        assert_eq!(areas.len(), 2);
        assert!(
            areas[0].contains(",2.1,") && areas[1].contains(",1.2,"),
            "{areas:?}"
        );
        let door = t.lines().find(|l| l.contains("=IFCDOOR(")).unwrap();
        assert!(
            door.contains(",2.1,1.,.DOOR.,.SINGLE_SWING_LEFT.,$)"),
            "{door}"
        );
        let win = t.lines().find(|l| l.contains("=IFCWINDOW(")).unwrap();
        assert!(win.contains(",1.2,1.,.WINDOW.,$,$)"), "{win}");
        // 13 attributes each: 4 rooted + 9
        for l in [door, win] {
            let body = &l[l.find("(").unwrap() + 1..l.len() - 2];
            assert_eq!(top_level_args(body), 13, "{l}");
        }
        let fill = t
            .lines()
            .find(|l| l.contains("=IFCRELFILLSELEMENT("))
            .unwrap();
        assert_eq!(
            top_level_args(&fill[fill.find("(").unwrap() + 1..fill.len() - 2]),
            6
        );
        // contained in the storey together with the walls
        assert!(t.lines().any(
            |l| l.contains("IFCRELCONTAINEDINSPATIALSTRUCTURE") && l.matches('#').count() == 6
        ));
        check_step(&t).unwrap();
        assert_eq!(t, export_ifc(&m).unwrap());
    }

    fn top_level_args(s: &str) -> usize {
        let (mut depth, mut n, mut q) = (0i32, 1, false);
        for ch in s.chars() {
            match ch {
                '\'' => q = !q,
                '(' if !q => depth += 1,
                ')' if !q => depth -= 1,
                ',' if !q && depth == 0 => n += 1,
                _ => {}
            }
        }
        n
    }

    #[test]
    fn multi_piece_layers_give_one_solid_per_piece() {
        // a tee: the stem's core cuts the host's finish into two pieces
        let mk = |a: V2, b: V2| Strip {
            a,
            b,
            layers: vec![
                Layer::with_priority(0.02, 5),
                Layer::with_priority(0.2, 1),
                Layer::with_priority(0.02, 5),
            ],
            offset0: -0.12,
            base: 0.0,
            height: 3.0,
        };
        let hi = mk(v2(0.0, 0.0), v2(10.0, 0.0));
        let lo = mk(v2(5.0, -4.0), v2(5.0, 0.0));
        let strips = [hi, lo];
        let j = join(&strips, Tol::default()).unwrap();
        let pieces: usize = j.pieces[0].iter().map(|l| l.len()).sum();
        assert_eq!(pieces, 4);
        let rings = outlines(&strips[0], &j.pieces, 0).unwrap();
        assert_eq!(rings.len(), pieces);
        let area: f64 = rings
            .iter()
            .map(|r| {
                (0..r.len())
                    .map(|i| r[i].0 * r[(i + 1) % r.len()].1 - r[(i + 1) % r.len()].0 * r[i].1)
                    .sum::<f64>()
                    / 2.0
            })
            .sum();
        assert!((area - (10.0 * 0.24 - 0.02 * 0.2)).abs() < 1e-9, "{area}");
    }

    #[test]
    fn deterministic() {
        let m = model();
        assert_eq!(export_ifc(&m).unwrap(), export_ifc(&m).unwrap());
    }

    #[test]
    fn check_detects_broken_ref_and_line() {
        let t = export_ifc(&model()).unwrap();
        let bad = t.replacen("IFCDIRECTION((0.,0.,1.))", "IFCDIRECTION(#99999)", 1);
        assert!(check_step(&bad).is_err());
        assert!(check_step(&t.replacen(");\n#", ")\n#", 1)).is_err());
    }

    #[test]
    fn guid_shape() {
        let g = guid("wall", 7);
        assert_eq!(g.len(), 24);
        assert_ne!(g, guid("wall", 8));
    }

    /// Needs a local validation venv: DDC_IFC_VAL_DIR holds `venv/Scripts/python.exe` and
    /// `ifcval.py`; run with --ignored. Skips when the variable or the files are missing.
    #[test]
    #[ignore = "local resource: external IFC validator (DDC_IFC_VAL_DIR)"]
    fn external_validation() {
        let Some(root) = std::env::var_os("DDC_IFC_VAL_DIR") else {
            eprintln!("skip: DDC_IFC_VAL_DIR not set");
            return;
        };
        let root = std::path::PathBuf::from(root);
        let (py, script) = (root.join("venv/Scripts/python.exe"), root.join("ifcval.py"));
        let (py, script) = (py.as_path(), script.as_path());
        if !py.exists() || !script.exists() {
            eprintln!("skip: validator not found under {}", root.display());
            return;
        }
        let dir = std::env::temp_dir().join("ddc_ifc_val");
        ddc_model::fs::create_dir_all(&dir).unwrap();
        for (name, m) in [
            ("walls.ifc", model()),
            ("doors.ifc", door_window_model()),
            ("leaning.ifc", lean_model(1.0)),
            ("tapered.ifc", lean_model(0.6)),
            ("slabs.ifc", crate::ifc::import::tests::slab_room_model()),
            ("swing.ifc", crate::ifc::import::tests::swing_model()),
            (
                "boundaries.ifc",
                crate::ifc::import::tests::separated_model(),
            ),
        ] {
            let f = dir.join(name);
            write_ifc_file(&m, &f).unwrap();
            let out = std::process::Command::new(py)
                .arg(script)
                .arg(f.to_string_lossy().replace('\\', "/"))
                .output()
                .unwrap();
            let o = String::from_utf8_lossy(&out.stdout);
            println!("{o}");
            assert!(
                o.contains("\"errors\": 0"),
                "{o}{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    #[test]
    fn non_finite_length_is_export_error_and_writes_nothing() {
        for bad in [f64::NAN, f64::INFINITY] {
            let mut m = Model::open(":memory:").unwrap();
            let lv = m.add_level("L", 0.0).unwrap();
            let t = m
                .add_wall_type(
                    "t",
                    &[LayerSpec {
                        material: "c".into(),
                        thickness: 0.2,
                    }],
                )
                .unwrap();
            let spec = WallSpec {
                a: (0.0, 0.0),
                b: (bad, 0.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            };
            if m.add_wall(&spec).is_err() {
                continue; // the model already refuses it: nothing to export
            }
            let err = export_ifc(&m).unwrap_err();
            assert!(err.contains("non-finite") || err.contains("zero"), "{err}");
            let f = std::env::temp_dir().join("ddc_nan_wall.ifc");
            let _ = ddc_model::fs::remove_file(&f);
            assert!(write_ifc_file(&m, &f).is_err());
            assert!(!f.exists());
        }
    }

    #[test]
    fn non_finite_level_elevation_is_export_error() {
        let mut m = Model::open(":memory:").unwrap();
        if m.add_level("L", f64::NAN).is_err() {
            return;
        }
        let err = export_ifc(&m).unwrap_err();
        assert!(err.contains("non-finite"), "{err}");
    }
    #[test]
    fn skylight_is_a_window_filling_an_opening_in_its_roof() {
        use ddc_model::{RoofKind, RoofSpec, SkylightSpec};
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let st = m
            .add_slab_type(
                "roof",
                &[LayerSpec {
                    material: "deck".into(),
                    thickness: 0.2,
                }],
            )
            .unwrap();
        let roof = m
            .add_roof(&RoofSpec {
                level: l,
                slab_type: st,
                offset: 3.0,
                overhang: 0.5,
                fascia: 0.0,
                kind: RoofKind::Footprint {
                    ring: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)],
                    slopes: vec![Some(30.0); 4],
                    mansard: None,
                },
            })
            .unwrap();
        m.add_skylight(&SkylightSpec {
            roof,
            center: (5.0, 1.0),
            width: 1.0,
            length: 1.2,
            curb: 0.15,
        })
        .unwrap();
        let t = export_ifc(&m).unwrap();
        check_step(&t).unwrap();
        assert_eq!(count(&t, "IFCROOF"), 1);
        assert_eq!(count(&t, "IFCWINDOW"), 1);
        assert_eq!(count(&t, "IFCOPENINGELEMENT"), 1);
        assert_eq!(count(&t, "IFCRELVOIDSELEMENT"), 1);
        assert_eq!(count(&t, "IFCRELFILLSELEMENT"), 1);
        // empty point lists do not occur
        assert!(!t.contains("IFCCARTESIANPOINTLIST3D(()"));
    }

    #[test]
    fn leaning_arc_wall_exports_lofted_cones_and_model_volume() {
        use crate::ifc::validate::validate_ifc;
        let mut m = model();
        let first: i64 = m
            .sql()
            .query_row("SELECT MIN(id) FROM wall", [], |x| x.get(0))
            .unwrap();
        m.set_wall_bulge(first, 0.2).unwrap();
        m.set_wall_lean(first, Lean::new(6f64.to_radians(), 0.8)).unwrap();
        let t = export_ifc(&m).unwrap();
        assert_eq!(count(&t, "IFCWALL"), 4);
        assert_eq!(count(&t, "IFCDOOR"), 1);
        assert!(t.contains("'Body','Tessellation'"));
        let model_vol: f64 = m.material_volumes().unwrap().iter().map(|v| v.1).sum();
        assert!((net_sum(&t) - model_vol).abs() <= 1e-9, "{} vs {model_vol}", net_sum(&t));
        check_step(&t).unwrap();
        let rep = validate_ifc(t.as_bytes());
        assert!(rep.is_clean(), "{:?}", rep.errors);
        let opts = IfcOptions {
            schema: IfcSchema::Ifc2x3,
            timestamp: Some("2026-01-01T00:00:00".into()),
            ..Default::default()
        };
        let (old, _) = export_ifc_with(&m, &opts).unwrap();
        assert_eq!(count(&old, "IFCTRIANGULATEDFACESET"), 0);
        let rep = validate_ifc(old.as_bytes());
        assert!(rep.is_clean(), "{:?}", rep.errors);
    }

    /// One spline wall of two layers with a door on one of its pieces; `rational`: the axis is
    /// a quarter circle (weighted) instead of a cubic through points.
    fn spline_model(rational: bool) -> (Model, i64) {
        use ddc_geom::nurbs::Curve;
        use ddc_geom::v3;
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let layers = [("brick", 0.2), ("insulation", 0.1)].map(|(n, t)| LayerSpec {
            material: n.into(),
            thickness: t,
        });
        let t = m.add_wall_type("ext", &layers).unwrap();
        let pts = [(0.0, 0.0), (4.0, 2.0), (8.0, -1.0), (12.0, 1.0)];
        let mut s = ddc_model::SplineWallSpec::through(lv, t, &pts, 3.0).unwrap();
        // a 2 cm fit, as callers set: at the 1 mm default this S axis folds into arcs under 0.8 m
        s.tol = 0.02;
        if rational {
            let (x, y) = (v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0));
            s.axis = Curve::arc(v3(0.0, 0.0, 0.0), x, y, 5.0, 0.0, 1.5).unwrap();
        }
        let sid = m.add_spline_wall(&s).unwrap();
        // an opening sits inside one piece of the arc chain: the longest one, centred
        let pieces = m.spline_wall_pieces(sid).unwrap();
        let lens: Vec<f64> = pieces.iter().map(|&w| m.wall_length(w).unwrap()).collect();
        let k = (0..pieces.len()).max_by(|&a, &b| lens[a].total_cmp(&lens[b])).unwrap();
        assert!(lens[k] > 1.0, "{lens:?}");
        let door = OpeningSpec {
            along: (lens[k] - 0.9) / 2.0,
            width: 0.9,
            sill: 0.0,
            height: 2.1,
            kind: "door".into(),
        };
        m.add_opening(pieces[k], &door).unwrap();
        (m, sid)
    }

    #[test]
    fn spline_wall_exports_as_one_wall_with_its_exact_axis() {
        use crate::ifc::validate::validate_ifc;
        for rational in [false, true] {
            let (m, sid) = spline_model(rational);
            assert!(rational || m.spline_wall_pieces(sid).unwrap().len() >= 2);
            let t = export_ifc(&m).unwrap();
            assert_eq!(count(&t, "IFCWALL"), 1, "one wall, not one per piece");
            assert_eq!(count(&t, "IFCMATERIALLAYERSETUSAGE"), 1);
            assert_eq!(count(&t, "IFCELEMENTQUANTITY") - count(&t, "IFCDOOR"), 1);
            let (plain, weighted) = (
                count(&t, "IFCBSPLINECURVEWITHKNOTS"),
                count(&t, "IFCRATIONALBSPLINECURVEWITHKNOTS"),
            );
            assert_eq!((plain, weighted), if rational { (0, 1) } else { (1, 0) });
            assert_eq!(count(&t, "IFCTRIMMEDCURVE"), 0, "no piece axes");
            assert_eq!(count(&t, "IFCINDEXEDPOLYCURVE"), 0, "no piece bodies");
            assert_eq!(count(&t, "IFCARBITRARYCLOSEDPROFILEDEF"), 2, "a body per layer");
            // the door voids the spline wall
            assert_eq!(count(&t, "IFCOPENINGELEMENT"), 1);
            assert_eq!(count(&t, "IFCDOOR"), 1);
            let wall = t.lines().find(|l| l.contains("=IFCWALL(")).unwrap();
            let wid = wall.split('=').next().unwrap();
            let void = t.lines().find(|l| l.contains("=IFCRELVOIDSELEMENT(")).unwrap();
            assert!(void.contains(&format!("{wid},")), "{void}");
            // the model's exact quantities
            let q = m.spline_wall_quantities(sid).unwrap();
            let net: f64 = q.iter().map(|x| x.volume).sum();
            assert!((net_sum(&t) - net).abs() <= 1e-9, "{} vs {net}", net_sum(&t));
            let len = ddc_geom::wall_spline::SplineAxis::new(m.spline_wall(sid).unwrap().axis)
                .unwrap()
                .length();
            let qlen = t
                .lines()
                .find(|l| l.contains("IFCQUANTITYLENGTH('Length'"))
                .and_then(|l| l.rsplit(',').nth(1)?.parse::<f64>().ok())
                .unwrap();
            assert!((qlen - len).abs() <= 1e-9, "{qlen} vs {len}");
            check_step(&t).unwrap();
            let rep = validate_ifc(t.as_bytes());
            assert!(rep.is_clean(), "{:?}", rep.errors);
            // IFC2X3 has no B-spline with knots: the axis becomes a polyline along the curve
            let opts = IfcOptions {
                schema: IfcSchema::Ifc2x3,
                timestamp: Some("2026-01-01T00:00:00".into()),
                ..Default::default()
            };
            let (old, _) = export_ifc_with(&m, &opts).unwrap();
            assert_eq!(count(&old, "IFCBSPLINECURVEWITHKNOTS"), 0);
            assert_eq!(count(&old, "IFCRATIONALBSPLINECURVEWITHKNOTS"), 0);
            let axis = old.lines().find(|l| l.contains("'Axis','Curve2D'")).unwrap();
            let line = axis.split("'Curve2D',(").nth(1).unwrap().trim_end_matches("));");
            let poly = old.lines().find(|l| l.starts_with(&format!("{line}="))).unwrap();
            assert!(poly.contains("=IFCPOLYLINE(") && poly.matches('#').count() > 8, "{poly}");
            let rep = validate_ifc(old.as_bytes());
            assert!(rep.is_clean(), "{:?}", rep.errors);
        }
    }

    /// STEP entities of an exported file: id -> (NAME, top-level arguments).
    fn step_entities(t: &str) -> std::collections::HashMap<u32, (String, Vec<String>)> {
        let mut out = std::collections::HashMap::new();
        for line in t.lines() {
            let Some(rest) = line.strip_prefix('#') else { continue };
            let Some((id, body)) = rest.split_once('=') else { continue };
            let Ok(id) = id.trim().parse::<u32>() else { continue };
            let Some((name, args)) = body.trim().split_once('(') else { continue };
            let args = args.trim_end().trim_end_matches(';').trim_end_matches(')');
            let (mut parts, mut depth, mut quoted, mut cur) = (vec![], 0i32, false, String::new());
            for ch in args.chars() {
                match ch {
                    '\'' => {
                        quoted = !quoted;
                        cur.push(ch);
                    }
                    '(' if !quoted => {
                        depth += 1;
                        cur.push(ch);
                    }
                    ')' if !quoted => {
                        depth -= 1;
                        cur.push(ch);
                    }
                    ',' if !quoted && depth == 0 => parts.push(std::mem::take(&mut cur)),
                    _ => cur.push(ch),
                }
            }
            parts.push(cur);
            out.insert(id, (name.trim().to_string(), parts));
        }
        out
    }

    fn refs(arg: &str) -> Vec<u32> {
        arg.split(|c: char| !(c.is_ascii_digit() || c == '#'))
            .filter_map(|p| p.strip_prefix('#').and_then(|n| n.parse().ok()))
            .collect()
    }


    #[test]
    fn a_wall_outline_with_a_niche_is_extruded_across_and_a_mitred_one_is_cut() {
        use ddc_geom::sketch::ElevationProfile;
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("t", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        let wall = |m: &mut Model, a, b| {
            m.add_wall(&WallSpec { a, b, level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
                .unwrap()
        };
        let w = wall(&mut m, (0.0, 0.0), (6.0, 0.0));
        let outline = ElevationProfile {
            outer: vec![(0.0, 0.0), (6.0, 0.0), (6.0, 1.0), (5.0, 1.0), (5.0, 2.0), (6.0, 2.0), (6.0, 3.0), (0.0, 3.0)],
            holes: vec![],
        };
        m.set_wall_profile(w, Some(&outline)).unwrap();
        let t = export_ifc(&m).unwrap();
        assert!(!t.contains("IFCBOOLEANRESULT("), "the outline itself, nothing to clip or cut");
        // a corner mitres the end: the niche is taken out of the body as built
        wall(&mut m, (6.0, 0.0), (6.0, 4.0));
        let t = export_ifc(&m).unwrap();
        assert!(t.contains(".DIFFERENCE."));
    }

    #[test]
    fn a_reimport_does_not_bend_a_wall_with_a_niche() {
        use ddc_geom::sketch::ElevationProfile;
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("t", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        let w = m
            .add_wall(&WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None })
            .unwrap();
        let mut n = Model::open(":memory:").unwrap();
        crate::ifc::import_ifc(&mut n, export_ifc(&m).unwrap().as_bytes()).unwrap();
        let there: i64 = n.sql().query_row("SELECT min(id) FROM wall", [], |x| x.get(0)).unwrap();
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 1.0), (5.0, 1.0), (5.0, 2.0), (6.0, 2.0), (6.0, 3.0), (0.0, 3.0)];
        n.set_wall_profile(there, Some(&ElevationProfile { outer, holes: vec![] })).unwrap();
        m.set_wall_bulge(w, 0.3).unwrap();
        let rep = crate::ifc::import_ifc(&mut n, export_ifc(&m).unwrap().as_bytes()).unwrap();
        assert_eq!(n.wall_bulge(there).unwrap(), 0.0);
        assert!(rep.warnings.iter().any(|x| x.contains("kept straight")), "{:?}", rep.warnings);
    }

    #[test]
    fn walls_under_a_roof_are_clipped_bodies_without_a_full_height_box() {
        use ddc_model::{RoofKind, RoofSpec};
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let layer = |n: &str, t: f64| LayerSpec { material: n.into(), thickness: t };
        let wt = m.add_wall_type("ext", &[layer("Brick", 0.2)]).unwrap();
        let st = m.add_slab_type("Roof", &[layer("Tiles", 0.05), layer("Rafters", 0.15)]).unwrap();
        let p = [(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
        for i in 0..4 {
            m.add_wall(&WallSpec { a: p[i], b: p[(i + 1) % 4], level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: Some(0.0) })
                .unwrap();
        }
        m.add_roof(&RoofSpec {
            level: lv,
            slab_type: st,
            offset: 3.0,
            overhang: 0.0,
            fascia: 0.0,
            kind: RoofKind::Footprint { ring: p.to_vec(), slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None },
        })
        .unwrap();
        let t = export_ifc(&m).unwrap();
        let e = step_entities(&t);
        let num = |a: &str| a.trim().parse::<f64>().unwrap_or(f64::NAN);
        let ridge = 3.0 + 3.0 * 30f64.to_radians().tan() - 0.2 / 30f64.to_radians().cos();
        // points of an IFCPOLYLINE
        let poly_pts = |id: u32| -> Vec<(f64, f64)> {
            refs(&e[&id].1[0])
                .iter()
                .map(|q| {
                    let c: Vec<f64> = e[q].1[0].trim_matches(|ch| ch == '(' || ch == ')').split(',').map(num).collect();
                    (c[0], c[1])
                })
                .collect()
        };
        let walls: Vec<&Vec<String>> = e.values().filter(|v| v.0 == "IFCWALL").map(|v| &v.1).collect();
        assert_eq!(walls.len(), 4);
        let (mut gables, mut eaves) = (0, 0);
        for w in walls {
            // only this wall's own body items: Representation -> shape -> 'Body' representation
            let items: Vec<u32> = refs(&w[6])
                .iter()
                .flat_map(|id| refs(&e[id].1[2]))
                .filter_map(|id| e.get(&id))
                .filter(|r| r.0 == "IFCSHAPEREPRESENTATION" && r.1[1].contains("Body"))
                .flat_map(|r| {
                    assert!(r.1[2].contains("CSG"), "body kind {}", r.1[2]);
                    refs(&r.1[3])
                })
                .collect();
            assert_eq!(items.len(), 1, "one body item per single-layer wall");
            let b = &e[&items[0]];
            assert_eq!(b.0, "IFCBOOLEANRESULT", "no bare full-height box under a roof");
            assert!(b.1[0].contains(".INTERSECTION."));
            let (body, clip) = (&e[&refs(&b.1[1])[0]], &e[&refs(&b.1[2])[0]]);
            assert_eq!((body.0.as_str(), clip.0.as_str()), ("IFCEXTRUDEDAREASOLID", "IFCEXTRUDEDAREASOLID"));
            let (rise, across) = (num(&body.1[3]), num(&clip.1[3]));
            assert!(across > 0.2 + 1.0, "clip solid spans the wall thickness and more: {across}");
            // the clip's profile is the wall elevation: x along the axis, y up
            let prof = poly_pts(refs(&e[&refs(&clip.1[0])[0]].1[2])[0]);
            let top = prof.iter().fold(f64::MIN, |m, q| m.max(q.1));
            if (rise - ridge).abs() < 1e-3 {
                gables += 1;
                assert!((top - ridge).abs() < 1e-3, "gable clip peaks at the ridge {ridge}: {top}");
                assert!(prof.iter().any(|q| (q.0 - 3.0).abs() < 1e-3 && (q.1 - ridge).abs() < 1e-3));
            } else {
                eaves += 1;
                assert!((rise - 3.0).abs() < 1e-6, "eave wall box stays 3 m: {rise}");
                assert!(top < 3.0 - 0.1, "eave clip cuts below the wall height: {top}");
            }
        }
        assert_eq!((gables, eaves), (2, 2));
    }

    /// A gable house with a window in every wall: the drawn bodies, the wall quantities and the
    /// solids of the exported file hold the same volume.
    #[test]
    fn drawn_walls_quantities_and_file_agree_under_a_gable_roof() {
        use ddc_geom::layered::{join, layer_footprints, Layer, Opening, Strip};
        use ddc_model::{RoofKind, RoofSpec};
        const LAYERS: [f64; 3] = [0.02, 0.24, 0.12];
        let tol = ddc_geom::Tol::default();
        let total: f64 = LAYERS.iter().sum();
        let win = Opening { along: 3.0, width: 1.2, sill: 0.8, height: 1.4 };
        let gap = win.width * win.height * total;
        for height in [3.0, 9.0] {
            let mut m = Model::open(":memory:").unwrap();
            let lv = m.add_level("L1", 0.0).unwrap();
            let layer = |t: f64| LayerSpec { material: "Brick".into(), thickness: t };
            let wt = m.add_wall_type("ext", &LAYERS.map(layer)).unwrap();
            let st = m.add_slab_type("Roof", &[layer(0.2)]).unwrap();
            let p = [(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
            let walls: Vec<i64> = (0..4)
                .map(|i| {
                    let spec = WallSpec { a: p[i], b: p[(i + 1) % 4], level: lv, base_offset: 0.0, height, wall_type: wt, offset0: None };
                    m.add_wall(&spec).unwrap()
                })
                .collect();
            for &w in &walls {
                let o = ddc_model::OpeningSpec { along: win.along, width: win.width, sill: win.sill, height: win.height, kind: "window".into() };
                m.add_opening(w, &o).unwrap();
            }
            let kind = RoofKind::Footprint { ring: p.to_vec(), slopes: vec![Some(35.0), None, Some(35.0), None], mansard: None };
            m.add_roof(&RoofSpec { level: lv, slab_type: st, offset: 3.0, overhang: 0.6, fascia: 0.0, kind }).unwrap();

            let qty: Vec<f64> = walls
                .iter()
                .map(|w| m.sql().query_row("SELECT sum(volume) FROM wall_qty WHERE wall=?1", [w], |r| r.get(0)).unwrap())
                .collect();

            let tops: Vec<Vec<(f64, f64)>> = walls.iter().map(|&w| m.wall_top_profile(w).unwrap().expect("under the roof")).collect();
            let strips: Vec<Strip> = (0..4)
                .map(|i| {
                    let (a, b) = (p[i], p[(i + 1) % 4]);
                    let rise = tops[i].iter().fold(height, |h, q| h.max(q.1));
                    let layers = LAYERS.iter().map(|&t| Layer::new(t)).collect();
                    Strip { a: v2(a.0, a.1), b: v2(b.0, b.1), layers, offset0: -total / 2.0, base: 0.0, height: rise }
                })
                .collect();
            let joined = join(&strips, tol).unwrap();
            let fps: Vec<_> = strips.iter().enumerate().map(|(i, s)| layer_footprints(s, &joined.pieces[i], i, tol).unwrap()).collect();
            let wins: [Vec<Opening>; 4] = std::array::from_fn(|_| vec![win]);
            let cut = ddc_geom::cut::cut_walls(&strips, &fps, &wins, &[], &[], tol);
            for i in 0..4 {
                let s = &strips[i];
                let drawn: f64 = cut.walls[i]
                    .iter()
                    .flatten()
                    .map(|b| {
                        let mut mesh = b.as_ref().unwrap().mesh.clone();
                        ddc_geom::top::apply(&mut mesh, s.a, s.dir(), s.base, s.height, &tops[i]);
                        mesh.volume()
                    })
                    .sum();
                assert!((drawn - qty[i]).abs() < 1e-6, "height {height}, wall {i}: {drawn} m3 drawn, {} m3 in the quantities", qty[i]);
            }

            let t = export_ifc(&m).unwrap();
            let e = step_entities(&t);
            let num = |a: &str| a.trim().parse::<f64>().unwrap_or(f64::NAN);
            let pts = |id: u32| -> Vec<(f64, f64)> {
                refs(&e[&id].1[0])
                    .iter()
                    .map(|q| {
                        let c: Vec<f64> = e[q].1[0].trim_matches(|ch| ch == '(' || ch == ')').split(',').map(num).collect();
                        (c[0], c[1])
                    })
                    .collect()
            };
            // outline of an extruded solid
            let outline = |id: u32| pts(refs(&e[&refs(&e[&id].1[0])[0]].1[2])[0]);
            let mut file: Vec<f64> = e
                .values()
                .filter(|v| v.0 == "IFCWALL")
                .map(|w| {
                    refs(&w.1[6])
                        .iter()
                        .flat_map(|id| refs(&e[id].1[2]))
                        .filter(|id| e[id].0 == "IFCSHAPEREPRESENTATION" && e[id].1[1].contains("Body"))
                        .flat_map(|id| refs(&e[&id].1[3]))
                        .map(|id| {
                            let b = &e[&id];
                            assert!(b.0 == "IFCBOOLEANRESULT" && b.1[0].contains(".INTERSECTION."), "{}", b.0);
                            // the plan outline, as high as the wall's elevation allows at each point
                            let plan: Vec<_> = outline(refs(&b.1[1])[0]).iter().map(|q| v2(q.0, q.1)).collect();
                            let side = outline(refs(&b.1[2])[0]);
                            let top: Vec<_> = side[2..side.len() - 1].iter().rev().copied().collect();
                            ddc_geom::top::integral(&plan[..plan.len() - 1], v2(0.0, 0.0), v2(1.0, 0.0), &top).abs()
                        })
                        .sum()
                })
                .collect();
            let mut gross: Vec<f64> = qty.iter().map(|q| q + gap).collect();
            file.sort_by(f64::total_cmp);
            gross.sort_by(f64::total_cmp);
            assert_eq!(file.len(), 4);
            for (f, g) in file.iter().zip(&gross) {
                assert!((f - g).abs() < 1e-3, "height {height}: {file:?} m3 in the file, {gross:?} m3 in the model");
            }
        }
    }

    #[test]
    fn an_arc_wall_with_a_top_profile_is_clipped_in_sectors() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("ext", &[LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        let w = m
            .add_arc_wall(&WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: Some(0.0) }, 0.3)
            .unwrap();
        let ax = ddc_geom::arc::ArcAxis::new(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), 0.3, ddc_geom::Tol::default()).unwrap();
        let l = ax.length();
        m.set_wall_top_profile(w, Some(&[(0.0, 1.0), (l / 2.0, 2.5), (l, 1.0)])).unwrap();
        let t = export_ifc(&m).unwrap();
        let e = step_entities(&t);
        let num = |a: &str| a.trim().parse::<f64>().unwrap_or(f64::NAN);
        let wall = e.values().find(|v| v.0 == "IFCWALL").expect("one wall");
        let items: Vec<u32> = refs(&wall.1[6])
            .iter()
            .flat_map(|id| refs(&e[id].1[2]))
            .filter_map(|id| e.get(&id))
            .filter(|r| r.0 == "IFCSHAPEREPRESENTATION" && r.1[1].contains("Body"))
            .flat_map(|r| {
                assert!(r.1[2].contains("CSG"), "body kind {}", r.1[2]);
                refs(&r.1[3])
            })
            .collect();
        assert!(items.len() >= 6, "faceted into sectors: {}", items.len());
        let (mut top, mut low) = (f64::MIN, f64::MAX);
        for id in items {
            let b = &e[&id];
            assert_eq!(b.0, "IFCBOOLEANRESULT");
            let clip = &e[&refs(&b.1[2])[0]];
            let body = &e[&refs(&b.1[1])[0]];
            assert!(num(&clip.1[3]) > 1.2, "clip spans the wall thickness");
            assert!((num(&body.1[3]) - 3.0).abs() < 1e-6, "body box to the wall height");
            let poly = &e[&refs(&e[&refs(&clip.1[0])[0]].1[2])[0]];
            for q in refs(&poly.1[0]) {
                let c: Vec<f64> = e[&q].1[0].trim_matches(|ch| ch == '(' || ch == ')').split(',').map(num).collect();
                top = top.max(c[1]);
                if c[1] > 0.5 {
                    low = low.min(c[1]);
                }
            }
        }
        assert!((top - 2.5).abs() < 1e-3, "the clips peak at the profile's 2.5: {top}");
        assert!((low - 1.0).abs() < 1e-3, "and drop to its 1.0 at the ends: {low}");
        let rep = validate_ifc(t.as_bytes());
        assert!(rep.is_clean(), "{:?}", rep.errors);
    }
    /// A corner joint carries an arc wall past its axis ends: there too the exported body goes on
    /// along the slope of its top, as the model has it.
    #[test]
    fn an_arc_wall_with_corners_keeps_its_slope_past_the_axis_ends() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let layer = |t| LayerSpec { material: "Brick".into(), thickness: t };
        let wt = m.add_wall_type("ext", &[layer(0.4)]).unwrap();
        let st = m.add_slab_type("roof", &[layer(0.2)]).unwrap();
        let (a, b, far) = ((0.0, 0.0), (6.0, 0.0), -4.0);
        let spec = |a, b| WallSpec { a, b, level: lv, base_offset: 0.0, height: 9.0, wall_type: wt, offset0: None };
        let w = m.add_arc_wall(&spec(a, b), 0.3).unwrap();
        m.add_wall(&spec(a, (0.0, far))).unwrap();
        m.add_wall(&spec(b, (6.0, far))).unwrap();
        let ring = vec![(-2.0, -6.0), (8.0, -6.0), (8.0, 6.0), (-2.0, 6.0)];
        let kind = ddc_model::RoofKind::Footprint { ring, slopes: vec![None, None, None, Some(20.0)], mansard: None };
        m.add_roof(&ddc_model::RoofSpec { level: lv, slab_type: st, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
        let line = m.wall_top_profile(w).unwrap().expect("cut by the roof");
        let ax = ddc_geom::arc::ArcAxis::new(ddc_geom::v2(0.0, 0.0), ddc_geom::v2(6.0, 0.0), 0.3, ddc_geom::Tol::default()).unwrap();
        let t = export_ifc(&m).unwrap();
        let e = step_entities(&t);
        let num = |a: &str| a.trim().parse::<f64>().unwrap_or(f64::NAN);
        let points = |solid: u32| -> Vec<(f64, f64)> {
            let poly = &e[&refs(&e[&refs(&e[&solid].1[0])[0]].1[2])[0]];
            let at = |q: u32| e[&q].1[0].trim_matches(|ch| ch == '(' || ch == ')').split(',').map(num).collect::<Vec<f64>>();
            refs(&poly.1[0]).into_iter().map(at).map(|c| (c[0], c[1])).collect()
        };
        // the arc wall is the one with a row of sectors; its frame is the world
        let bodies = |wall: &(String, Vec<String>)| -> Vec<u32> {
            let shapes = refs(&wall.1[6]).into_iter().flat_map(|id| refs(&e[&id].1[2]));
            shapes.filter(|id| e[id].1[1].contains("Body")).flat_map(|id| refs(&e[&id].1[3])).collect()
        };
        let items = e.values().filter(|v| v.0 == "IFCWALL").map(bodies).max_by_key(Vec::len).unwrap();
        assert!(items.len() >= 6, "faceted into sectors: {}", items.len());
        let (mut from, mut to, mut low, mut high) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for id in items {
            let b = &e[&id];
            for (x, y) in points(refs(&b.1[1])[0]) {
                let u = ax.param_of(ddc_geom::v2(x, y));
                (from, to) = (from.min(u), to.max(u));
            }
            for (_, z) in points(refs(&b.1[2])[0]).into_iter().filter(|p| p.1 > 0.5) {
                (low, high) = (low.min(z), high.max(z));
            }
        }
        assert!(from < -0.05 && to > ax.length() + 0.05, "the corners go past the axis: {from} to {to}");
        let at = |u: f64| ddc_geom::top::height_at(&line, u);
        assert!((low - at(from)).abs() < 1e-3, "the low corner is {low} high, the model has {}", at(from));
        assert!((high - at(to)).abs() < 1e-3, "the high corner is {high} high, the model has {}", at(to));
    }

    /// By hand: see `layered_walls_of_different_height_at_a_corner` of the model.
    #[test]
    fn a_layered_wall_over_a_lower_one_exports_the_volume_by_hand() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let lay = |t: f64| LayerSpec { material: format!("M{t}"), thickness: t };
        let wall_type = m.add_wall_type("Layers", &[lay(0.02), lay(0.15), lay(0.03)]).unwrap();
        for (b, height) in [((4.0, 0.0), 3.0), ((0.0, 3.0), 2.0)] {
            m.add_wall(&WallSpec { a: (0.0, 0.0), b, level, base_offset: 0.0, height, wall_type, offset0: None }).unwrap();
        }
        let text = export_ifc(&m).unwrap();
        let written: Vec<f64> = text
            .lines()
            .filter(|l| l.contains("IFCQUANTITYVOLUME('NetVolume'"))
            .map(|l| l.rsplit(',').nth(1).unwrap().parse().unwrap())
            .collect();
        for hand in [2.4165, 1.2035] {
            assert!(written.iter().any(|v| (v - hand).abs() < 1e-4), "by hand {hand}, IFC {written:?}");
        }
    }

    #[test]
    fn a_wall_off_its_axis_under_a_slope_exports_the_scheduled_volume() {
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let slab_type = m.add_slab_type("roof", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
        let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (0.0, 8.0)];
        let slopes = vec![Some(35.0), None, Some(35.0), None];
        let kind = ddc_model::RoofKind::Footprint { ring, slopes, mansard: None };
        m.add_roof(&ddc_model::RoofSpec { level: l, slab_type, offset: 3.0, overhang: 0.0, fascia: 0.0, kind }).unwrap();
        let t = m.add_wall_type("thick", &[LayerSpec { material: "brick".into(), thickness: 0.4 }]).unwrap();
        let w = m
            .add_wall(&WallSpec { a: (2.0, 2.0), b: (6.0, 2.0), level: l, base_offset: 0.0, height: 9.0, wall_type: t, offset0: Some(0.0) })
            .unwrap();
        let q: f64 = m.sql().query_row("SELECT SUM(volume) FROM wall_qty WHERE wall=?1", [w], |r| r.get(0)).unwrap();
        let body: f64 = m.joined_parts("wall", w).unwrap().iter().map(|p| p.1.volume()).sum();
        // the roof writes a volume too: the wall's is the one that matches
        let text = export_ifc(&m).unwrap();
        let written: Vec<f64> = text
            .lines()
            .filter(|l| l.contains("IFCQUANTITYVOLUME('NetVolume'"))
            .map(|l| l.rsplit(',').nth(1).unwrap().parse().unwrap())
            .collect();
        assert!(written.iter().any(|v| (v - q).abs() < 1e-4), "schedule {q}, IFC {written:?}");
        assert!((body - q).abs() < 1e-3 * q, "schedule {q}, body {body}");
    }

    /// Layered straight walls that run into a round wall from inside, from outside and at an
    /// angle: the file is written, their ends are arcs and their volumes are the hand count.
    #[test]
    fn straight_walls_ending_on_a_round_wall_are_exported_with_arc_ends() {
        let sets: [&[f64]; 2] = [&[0.2, 0.1, 0.02], &[0.3, 0.08]];
        // radius of the round wall's axis, its thickness, the height of all walls
        let (rad, tr, h) = (5.0f64, 0.38, 3.0);
        for set in sets {
            let mut m = Model::open(":memory:").unwrap();
            let lv = m.add_level("L1", 0.0).unwrap();
            let layers = |t: &[f64]| -> Vec<LayerSpec> {
                t.iter().enumerate().map(|(k, t)| LayerSpec { material: format!("m{k}"), thickness: *t }).collect()
            };
            let round = m.add_wall_type("round", &layers(&[0.3, 0.08])).unwrap();
            let stem = m.add_wall_type("stem", &layers(set)).unwrap();
            let wall = |m: &mut Model, a: (f64, f64), b: (f64, f64), wall_type: i64| {
                let spec = WallSpec { a, b, level: lv, base_offset: 0.0, height: h, wall_type, offset0: None };
                m.add_wall(&spec).unwrap()
            };
            for (a, b) in [((rad, 0.0), (-rad, 0.0)), ((-rad, 0.0), (rad, 0.0))] {
                let id = wall(&mut m, a, b, round);
                m.set_wall_bulge(id, 1.0).unwrap();
            }
            let at = |deg: f64| (rad * deg.to_radians().cos(), rad * deg.to_radians().sin());
            // (start, end on the round wall's axis, the start is inside the circle)
            let stems = [((0.0, 2.0), at(90.0), true), ((0.0, -8.0), at(270.0), false), ((-1.0, 0.5), at(150.0), true)];
            let width: f64 = set.iter().sum();
            let mut hand = std::f64::consts::TAU * rad * tr * h;
            for (a, b, inside) in stems {
                wall(&mut m, a, b, stem);
                let len = (b.0 - a.0).hypot(b.1 - a.1);
                let d = ((b.0 - a.0) / len, (b.1 - a.1) / len);
                // the circle's centre along and across the straight wall, from its start
                let (u, v) = (-a.0 * d.0 - a.1 * d.1, a.0 * d.1 - a.1 * d.0);
                let r = if inside { rad - tr / 2.0 } else { rad + tr / 2.0 };
                // area under the face circle over [x0, x1] across the wall
                let f = |x: f64| (x * (r * r - x * x).sqrt() + r * r * (x / r).asin()) / 2.0;
                let under = f(width / 2.0 - v) - f(-width / 2.0 - v);
                hand += h * if inside { u * width + under } else { u * width - under };
            }
            let (t, warnings) = export_ifc_with_warnings(&m).unwrap();
            assert_eq!(count(&t, "IFCWALL"), 5);
            assert!(warnings.iter().all(|w| !w.contains("joined")), "{warnings:?}");
            // arcs in the body profiles: two per layer of a round wall, one per layer of a straight end
            let line = |id: &str| t.lines().find(|l| l.starts_with(&format!("{id}="))).unwrap();
            let arcs: usize = t
                .lines()
                .filter(|l| l.contains("=IFCARBITRARYCLOSEDPROFILEDEF("))
                .map(|l| line(l.rsplit(',').next().unwrap().trim_end_matches(");")).matches("IFCARCINDEX").count())
                .sum();
            assert_eq!(arcs, 2 * 2 * 2 + 3 * set.len());
            assert!((net_sum(&t) - hand).abs() < 1e-6, "{} vs {hand}", net_sum(&t));
            check_step(&t).unwrap();
            let rep = validate_ifc(t.as_bytes());
            assert!(rep.is_clean(), "{:?}", rep.errors);
            // a wall drawn over another one does not stop the file: it is written and named
            wall(&mut m, (0.0, -8.0), at(270.0), stem);
            let (t, warnings) = export_ifc_with_warnings(&m).unwrap();
            assert_eq!(count(&t, "IFCWALL"), 6);
            assert!(warnings.iter().any(|w| w.contains("joined") || w.contains("square ends")), "{warnings:?}");
        }
    }

    /// A wall whose outline cannot be built (data written past the editor) does not stop the
    /// file and is not dropped without a word: the export answer names it.
    #[test]
    fn a_wall_without_an_outline_is_named_and_the_rest_is_written() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let wt = m.add_wall_type("w", &[LayerSpec { material: "m".into(), thickness: 0.2 }]).unwrap();
        let mut ids = vec![];
        for y in [0.0, 20.0] {
            let spec = WallSpec { a: (0.0, y), b: (4.0, y), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
            ids.push(m.add_wall(&spec).unwrap());
        }
        m.sql().execute(&format!("UPDATE wall SET bx=ax, by=ay WHERE id={}", ids[1]), []).unwrap();
        let (t, warnings) = export_ifc_with_warnings(&m).unwrap();
        assert_eq!(count(&t, "IFCWALL"), 1);
        let named = format!("wall {}: its outline cannot be built", ids[1]);
        assert!(warnings.iter().any(|w| w.starts_with(&named)), "{warnings:?}");
        assert!((net_sum(&t) - 4.0 * 0.2 * 3.0).abs() < 1e-6, "{}", net_sum(&t));
    }
}
