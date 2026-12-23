// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Foreign type objects (IfcTypeProduct with representation maps) → families. A product whose
//! body is one mapped item of its type's map, placed upright and unscaled, becomes an instance
//! of a family made from that map: mesh bodies per style, the type's property sets as text
//! parameters, category and IFC class from the classes. Anything else stays a plain mesh.

use std::collections::HashMap;

use ddc_geom::component::from_mesh::{family_text, ImportSpec, Insertion, MeshPart};
use ddc_geom::component::meshbody::MeshBody;
use ddc_geom::component::{Category, Family, Hosting, Port, PortSide};
use ddc_geom::math::v3;
use ddc_model::MepDomain;

use crate::ifc::schema_graph;

use super::mep_links::pset_num;
use super::segments::kind_said;
use super::{dot, Entity, Frame, Rd, StepFile, Value, Why};

/// Family made from one representation map, shared by every instance of the map.
#[derive(Clone, Debug)]
pub(super) struct TypeFamily {
    pub def: String,
    pub type_name: String,
    pub type_vals: String,
    /// What was simplified in the map's bodies; told for every instance.
    pub approx: Vec<Why>,
    /// Connector names and their points in the family.
    ports: Vec<(String, [f64; 3])>,
}

#[derive(Default)]
pub(super) struct Types {
    fams: HashMap<u32, Result<TypeFamily, Why>>,
    styles: Option<HashMap<u32, String>>,
}

/// Placement of an instance: world origin, rotation about z.
pub(super) struct Placed {
    pub fam: TypeFamily,
    pub at: [f64; 3],
    pub rotation: f64,
    /// Port entity → connector of the family.
    pub ports: Vec<(u32, String)>,
}

/// Classes with their own family category (upper case, without the `TYPE` suffix). The flag marks
/// those whose IFC class goes into the family's spec (`class_name`); the spelling comes from the
/// schema.
pub(super) const NATIVE: &[(&str, Category, bool)] = &[
    ("IFCDOOR", Category::Door, true),
    ("IFCWINDOW", Category::Window, true),
    ("IFCFURNITURE", Category::Furniture, true),
    ("IFCFURNISHINGELEMENT", Category::Furniture, true),
    ("IFCSYSTEMFURNITUREELEMENT", Category::Furniture, true),
    ("IFCSANITARYTERMINAL", Category::Plumbing, true),
    ("IFCWASTETERMINAL", Category::Plumbing, true),
    ("IFCFIRESUPPRESSIONTERMINAL", Category::Plumbing, true),
    ("IFCLIGHTFIXTURE", Category::Lighting, true),
    ("IFCLAMP", Category::Lighting, true),
    ("IFCAIRTERMINAL", Category::AirTerminal, true),
    ("IFCPIPEFITTING", Category::PipeFitting, true),
    ("IFCDUCTFITTING", Category::DuctFitting, true),
    ("IFCSTAIR", Category::Stairs, true),
    ("IFCSTAIRFLIGHT", Category::Stairs, true),
    ("IFCMEMBER", Category::Structural, true),
    ("IFCBEAM", Category::Structural, true),
    ("IFCCOLUMN", Category::Structural, true),
    ("IFCPLATE", Category::Structural, true),
    ("IFCGEOGRAPHICELEMENT", Category::Planting, true),
    ("IFCOUTLET", Category::Electrical, true),
    ("IFCSWITCHINGDEVICE", Category::Electrical, true),
    ("IFCELECTRICAPPLIANCE", Category::Electrical, true),
    ("IFCELECTRICDISTRIBUTIONBOARD", Category::Electrical, true),
    ("IFCCOMMUNICATIONSAPPLIANCE", Category::Electrical, true),
    ("IFCALARM", Category::Electrical, true),
    ("IFCSENSOR", Category::Electrical, true),
    ("IFCUNITARYEQUIPMENT", Category::Equipment, true),
    ("IFCBOILER", Category::Equipment, false),
    ("IFCCHILLER", Category::Equipment, false),
    ("IFCPUMP", Category::Equipment, true),
    ("IFCFAN", Category::Equipment, true),
    ("IFCTANK", Category::Equipment, true),
    ("IFCSPACEHEATER", Category::Equipment, true),
    ("IFCTRANSPORTELEMENT", Category::Equipment, false),
    ("IFCAUDIOVISUALAPPLIANCE", Category::Equipment, false),
    ("IFCBUILDINGELEMENTPROXY", Category::Generic, true),
];

/// Category by the entity class of the type or the occurrence (upper case, with or without
/// the `TYPE` suffix).
pub(super) fn category_of(class: &str) -> Category {
    let c = class.strip_suffix("TYPE").unwrap_or(class);
    let c = c.strip_suffix("STYLE").unwrap_or(c);
    NATIVE.iter().find(|n| n.0 == c).map_or(Category::Generic, |n| n.1)
}

/// IFC class in its schema spelling for the classes of [`NATIVE`] that carry it.
fn class_name(upper: &str) -> Option<&'static str> {
    NATIVE
        .iter()
        .find(|n| n.2 && n.0.eq_ignore_ascii_case(upper))
        .and_then(|n| schema_graph::spelling(n.0))
}

fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.clone()),
        Value::Enum(s) => Some(s.clone()),
        Value::Int(i) => Some(i.to_string()),
        Value::Real(r) => Some(format!("{r}")),
        Value::Typed(_, a) => a.first().and_then(text_of),
        _ => None,
    }
}

/// Single values of the type's property sets as `Pset.Name` → text.
fn type_props(f: &StepFile, ty: &Entity) -> Vec<(String, String)> {
    let mut out = vec![];
    for ps in Rd::refs(ty, 5) {
        if f.type_of(ps) != Some("IFCPROPERTYSET") {
            continue;
        }
        let Some(pe) = f.get(ps) else { continue };
        let set = Rd::arg(pe, 2).as_str().unwrap_or("");
        for p in Rd::refs(pe, 4) {
            if f.type_of(p) != Some("IFCPROPERTYSINGLEVALUE") {
                continue;
            }
            let Some(pv) = f.get(p) else { continue };
            if let (Some(n), Some(v)) = (Rd::arg(pv, 0).as_str(), text_of(Rd::arg(pv, 2))) {
                out.push((format!("{set}.{n}"), v));
            }
        }
    }
    out
}

/// Surface style name (or colour) by styled geometric item.
fn styles(f: &StepFile) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    for (id, ty) in f.iter() {
        if ty != "IFCSTYLEDITEM" {
            continue;
        }
        let Some(e) = f.get(id) else { continue };
        let Some(item) = Rd::arg(e, 0).as_ref() else { continue };
        let mut stack: Vec<u32> = Rd::refs(e, 1);
        let mut name = None;
        let mut guard = 0;
        while let Some(s) = stack.pop() {
            guard += 1;
            if guard > 64 {
                break;
            }
            match f.type_of(s) {
                Some("IFCPRESENTATIONSTYLEASSIGNMENT") => {
                    stack.extend(f.get(s).map(|x| Rd::refs(x, 0)).unwrap_or_default())
                }
                Some("IFCSURFACESTYLE") => {
                    let Some(se) = f.get(s) else { continue };
                    if let Some(n) = Rd::arg(se, 0).as_str().filter(|n| !n.is_empty()) {
                        name = Some(n.to_string());
                        break;
                    }
                    for r in Rd::refs(se, 2) {
                        if let Some(c) = f.get(r).and_then(|x| Rd::arg(x, 0).as_ref()) {
                            if let Some(ce) = f.get(c) {
                                let ch = |i: usize| Rd::arg(ce, i).as_f64().unwrap_or(0.0);
                                let to = |x: f64| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
                                name = Some(format!(
                                    "Colour #{:02X}{:02X}{:02X}",
                                    to(ch(1)),
                                    to(ch(2)),
                                    to(ch(3))
                                ));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(n) = name {
            out.insert(item, n);
        }
    }
    out
}

fn upright(fr: &Frame) -> bool {
    let unit = |v: [f64; 3]| (dot(v, v) - 1.0).abs() < 1e-6;
    unit(fr.x)
        && unit(fr.y)
        && unit(fr.z)
        && dot(fr.x, fr.y).abs() < 1e-6
        && (fr.z[2] - 1.0).abs() < 1e-6
        // right-handed: y = z × x
        && (fr.x[0] * fr.y[1] - fr.x[1] * fr.y[0] - 1.0).abs() < 1e-6
}

/// Points this near are one connector of a family, m.
const PORT_TOL: f64 = 0.01;

/// Connector from an IfcDistributionPort of the instance placed at `place`; None when the file
/// gives it no kind or no size.
fn connector(rd: &mut Rd, props: &HashMap<u32, Vec<u32>>, port: u32, place: &Frame) -> Option<Port> {
    const PIPE: &str = "Pset_DistributionPortTypePipe";
    const DUCT: &str = "Pset_DistributionPortTypeDuct";
    let f = rd.f;
    let e = f.get(port)?;
    let fr = rd.product_frame(e).ok()?;
    let scale = rd.scale;
    let num = |set: &str, key: &str| {
        pset_num(f, props, port, set, key).map(|v| v * scale).filter(|v| v.is_finite() && *v > 1e-4)
    };
    let pipe = num(PIPE, "NominalDiameter").or_else(|| num(PIPE, "OuterDiameter"));
    let wide = num(DUCT, "NominalWidth");
    let name = Rd::arg(e, 2).as_str().unwrap_or("").trim().to_string();
    let domain = match Rd::arg(e, 8).as_enum() {
        Some("PIPE") => MepDomain::Pipe,
        Some("DUCT") => MepDomain::Duct,
        Some("CABLECARRIER") => MepDomain::CableTray,
        Some("CABLE") => MepDomain::Conduit,
        _ if pipe.is_some() => MepDomain::Pipe,
        _ if wide.is_some() => MepDomain::Duct,
        _ => return None,
    };
    let (size, height) = match domain {
        MepDomain::Pipe => (pipe?, None),
        MepDomain::Duct => (wide?, num(DUCT, "NominalHeight")),
        _ => (num("DDC_PortSize", "NominalWidth")?, num("DDC_PortSize", "NominalHeight")),
    };
    let side = match Rd::arg(e, 7).as_enum() {
        Some("SINK") => Some(PortSide::Inlet),
        Some("SOURCE") => Some(PortSide::Outlet),
        _ => None,
    };
    let (at, d) = (place.local(fr.o), [dot(fr.z, place.x), dot(fr.z, place.y), dot(fr.z, place.z)]);
    Some(Port {
        system: kind_said(domain, Rd::arg(e, 9).as_enum().unwrap_or(""), &name),
        name: if name.is_empty() { "Port".into() } else { name },
        domain,
        side,
        at: v3(at[0], at[1], at[2]),
        dir: v3(d[0], d[1], d[2]),
        size,
        height,
    })
}

impl Types {
    /// Meshes of a representation map (origin applied), one part per surface style, and what was
    /// simplified in them.
    fn parts(&mut self, rd: &mut Rd, map: u32) -> Result<(Vec<MeshPart>, Vec<Why>), Why> {
        let f = rd.f;
        if self.styles.is_none() {
            self.styles = Some(styles(f));
        }
        let me = rd.ent(map, &["IFCREPRESENTATIONMAP"])?;
        let origin = rd.axis_placement(Rd::arg(me, 0))?;
        let rep = rd.ent(Rd::reference(me, 1)?, &[])?;
        let mut by_mat: ByMat = vec![];
        let mut approx = vec![];
        for item in Rd::refs(rep, 3) {
            let m = match rd.item_mesh(item, 0, &mut approx) {
                Ok(m) => m,
                Err(w) if super::tess::is_curve_only(w) => continue,
                Err(w) => return Err(w),
            };
            let mat = self
                .styles
                .as_ref()
                .and_then(|s| s.get(&item).cloned())
                .unwrap_or_else(|| "Default".into());
            push_mesh(&mut by_mat, &mat, &m, Some(&origin));
        }
        let parts = to_parts(by_mat);
        if parts.is_empty() {
            return Err("type map has no surfaces");
        }
        Ok((parts, approx))
    }

    /// Instance of a type family, or `None` when the product is not a plain placed type.
    pub(super) fn instance(
        &mut self,
        rd: &mut Rd,
        e: &Entity,
        class: &str,
        ty: Option<u32>,
        props: &HashMap<u32, Vec<u32>>,
        ports: &[u32],
    ) -> Option<Result<Placed, Why>> {
        let f = rd.f;
        let ty = ty?;
        let te = f.get(ty)?;
        let maps = Rd::refs(te, 6);
        if maps.is_empty() {
            return None;
        }
        let items = rd.body_items(e).ok()?;
        let &[it] = items.as_slice() else { return None };
        if f.type_of(it) != Some("IFCMAPPEDITEM") {
            return None;
        }
        let me = f.get(it)?;
        let src = Rd::arg(me, 0).as_ref()?;
        if !maps.contains(&src) {
            return None;
        }
        let fr = match rd.product_frame(e) {
            Ok(x) => x,
            Err(w) => return Some(Err(w)),
        };
        let target = match Rd::arg(me, 1).as_ref().map(|o| rd.operator(o)) {
            Some(Ok(t)) => t,
            Some(Err(w)) => return Some(Err(w)),
            None => return None,
        };
        let place = fr.then(&target);
        if !upright(&place) {
            return None;
        }
        if !self.fams.contains_key(&src) {
            let conns = ports.iter().filter_map(|p| connector(rd, props, *p, &place)).collect();
            let fam = self.family(rd, te, f.type_of(ty).unwrap_or(""), class, src, conns);
            self.fams.insert(src, fam);
        }
        let fam = match self.fams.get(&src)? {
            Ok(x) => x.clone(),
            Err(w) => return Some(Err(w)),
        };
        // the same connector of another instance stands at the same point of the family
        let mut mine = vec![];
        for p in ports {
            let Some(at) = f.get(*p).and_then(|e| rd.product_frame(e).ok()).map(|fr| place.local(fr.o)) else { continue };
            let far = |q: &[f64; 3]| (0..3).map(|i| (q[i] - at[i]).powi(2)).sum::<f64>().sqrt();
            let near = fam.ports.iter().min_by(|a, b| far(&a.1).total_cmp(&far(&b.1)));
            if let Some((n, _)) = near.filter(|x| far(&x.1) < PORT_TOL) {
                mine.push((*p, n.clone()));
            }
        }
        Some(Ok(Placed {
            ports: mine,
            fam,
            at: place.o,
            rotation: place.x[1].atan2(place.x[0]),
        }))
    }

    fn family(
        &mut self,
        rd: &mut Rd,
        te: &Entity,
        type_class: &str,
        class: &str,
        map: u32,
        connectors: Vec<Port>,
    ) -> Result<TypeFamily, Why> {
        let f = rd.f;
        let (parts, approx) = self.parts(rd, map)?;
        let name = Rd::arg(te, 2)
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Imported type")
            .to_string();
        let mut cat = category_of(type_class);
        if cat == Category::Generic {
            cat = category_of(class);
        }
        let mut spec = ImportSpec::new(&name, cat);
        spec.type_name = name.clone();
        // the occurrence keeps its own placement; hosts are not re-derived from foreign files
        spec.hosting = Hosting::None;
        spec.insertion = Insertion::Origin;
        let predefined = te
            .args()
            .last()
            .and_then(|v| v.as_enum())
            .filter(|p| *p != "NOTDEFINED" && *p != "USERDEFINED")
            .unwrap_or("NOTDEFINED");
        spec.ifc = class_name(class).map(|c| (c.to_string(), predefined.to_string()));
        spec.connectors = connectors;
        spec.props = type_props(f, te);
        if let Some(g) = Rd::arg(te, 0).as_str() {
            spec.props.push(("IfcType.GlobalId".into(), g.to_string()));
        }
        let def = family_text(&parts, &spec).map_err(|_| "type map does not make a family")?;
        let fam = Family::parse(&def).map_err(|_| "type map does not make a family")?;
        let t = fam.types.first().ok_or("type map does not make a family")?;
        let ports = fam.resolve(&t.values, &[]).and_then(|r| fam.ports(&r)).unwrap_or_default();
        Ok(TypeFamily {
            type_name: t.name.clone(),
            type_vals: fam.assignments_text(&t.values),
            ports: ports.into_iter().map(|p| (p.name, [p.at.x, p.at.y, p.at.z])).collect(),
            def,
            approx,
        })
    }
}

/// One foreign type object ready for the import wizard: meshes of its first body map in the
/// map's own axes and a proposed specification (category, IFC class, property sets).
#[derive(Clone, Debug)]
pub struct TypeDraft {
    pub guid: String,
    pub class: String,
    pub parts: Vec<MeshPart>,
    pub spec: ImportSpec,
}

fn reader(f: &StepFile) -> Result<Rd<'_>, String> {
    let u = super::props::units(f).map_err(|e| e.to_string())?;
    Ok(Rd {
        f,
        scale: u.length,
        angle: u.angle,
        frames: HashMap::new(),
        maps: HashMap::new(),
        fine: Default::default(),
    })
}

/// Every IfcTypeProduct with a representation map that tessellates. Doors and windows get a
/// wall host, Width/Height/Sill and an opening when the wizard keeps their category.
pub fn type_drafts(f: &StepFile) -> Result<Vec<TypeDraft>, String> {
    let mut rd = reader(f)?;
    let mut t = Types::default();
    let mut out = vec![];
    let ids: Vec<(u32, String)> = f
        .iter()
        .filter(|(_, ty)| ty.ends_with("TYPE") || ty.ends_with("STYLE"))
        .map(|(id, ty)| (id, ty.to_string()))
        .collect();
    for (id, ty) in ids {
        let Some(te) = f.get(id) else { continue };
        let Some(&map) = Rd::refs(te, 6).first() else { continue };
        if f.type_of(map) != Some("IFCREPRESENTATIONMAP") {
            continue;
        }
        let occ = ty.strip_suffix("TYPE").or_else(|| ty.strip_suffix("STYLE")).unwrap_or(&ty);
        let parts = match t.parts(&mut rd, map) {
            Ok((p, _)) => p,
            Err(_) => continue,
        };
        let name = Rd::arg(te, 2)
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Imported type")
            .to_string();
        let mut spec = ImportSpec::new(&name, category_of(&ty));
        spec.type_name = name;
        spec.props = type_props(f, te);
        let predefined = te
            .args()
            .last()
            .and_then(|v| v.as_enum())
            .unwrap_or("NOTDEFINED")
            .to_string();
        spec.ifc = class_name(occ).map(|c| (c.to_string(), predefined));
        out.push(TypeDraft {
            guid: Rd::arg(te, 0).as_str().unwrap_or("").to_string(),
            class: occ.to_string(),
            parts,
            spec,
        });
    }
    Ok(out)
}

/// Meshes of geometric items by material in a file that uses IFC entity names (STEP files are
/// renamed to them first); `scale` is metres per file unit.
pub(crate) fn item_parts(
    f: &StepFile,
    scale: f64,
    items: &[(u32, String)],
    skipped: &mut Vec<String>,
) -> Vec<MeshPart> {
    item_parts_with(f, scale, items, skipped, &mut |_, _| true)
}

/// As [`item_parts`], telling `report(done, all)` before each item; it returns false to stop
/// (the parts meshed so far are returned).
pub(crate) fn item_parts_with(
    f: &StepFile,
    scale: f64,
    items: &[(u32, String)],
    skipped: &mut Vec<String>,
    report: &mut dyn FnMut(usize, usize) -> bool,
) -> Vec<MeshPart> {
    let mut rd = Rd {
        f,
        scale,
        angle: 1.0,
        frames: HashMap::new(),
        maps: HashMap::new(),
        fine: Default::default(),
    };
    let mut by_mat: Vec<(String, Vec<[f64; 3]>, Vec<[u32; 3]>)> = vec![];
    let mut approx = vec![];
    for (k, (item, mat)) in items.iter().enumerate() {
        if !report(k, items.len()) {
            break;
        }
        match rd.item_mesh(*item, 0, &mut approx) {
            Ok(m) => push_mesh(&mut by_mat, mat, &m, None),
            Err(w) if super::tess::is_curve_only(w) => {}
            Err(w) => skipped.push(format!("#{item} {}: {w}", f.type_of(*item).unwrap_or(""))),
        }
    }
    skipped.extend(approx.iter().map(|w| format!("approximated: {w}")));
    to_parts(by_mat)
}

type ByMat = Vec<(String, Vec<[f64; 3]>, Vec<[u32; 3]>)>;

fn push_mesh(by_mat: &mut ByMat, mat: &str, m: &super::tess::Tri, fr: Option<&Frame>) {
    let k = match by_mat.iter().position(|x| x.0 == mat) {
        Some(k) => k,
        None => {
            by_mat.push((mat.to_string(), vec![], vec![]));
            by_mat.len() - 1
        }
    };
    let (_, p, t) = &mut by_mat[k];
    let base = p.len() as u32;
    p.extend(m.p.iter().map(|q| fr.map_or(*q, |fr| fr.apply(*q))));
    t.extend(m.t.iter().map(|x| x.map(|i| i + base)));
}

fn to_parts(by_mat: ByMat) -> Vec<MeshPart> {
    by_mat
        .into_iter()
        .filter_map(|(material, p, t)| {
            let pos = p.into_iter().map(|q| v3(q[0], q[1], q[2])).collect();
            MeshBody::new(pos, t).ok().map(|body| MeshPart { material, body })
        })
        .collect()
}
