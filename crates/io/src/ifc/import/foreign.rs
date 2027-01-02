// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What of a file the plan has no place for: entities of `foreign::CLASSES` the plan made
//! nothing of, their property sets, classifications and types, and the relations that reach
//! them (see `ifc::foreign`). Lengths, areas and volumes are stored in SI.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::loads;
use super::props::Units;
use super::{Plan, Rd};
use crate::ifc::foreign::{ser, Unit, ASSEMBLY, ASSEMBLY_TYPE, CLASSES};
use crate::ifc::loads_common::ACTIONS;
use crate::ifc::reader::{refs_of, StepFile, Value};
use crate::ifc::step::is_global_id;

/// Most entities one property set or classification may pull in.
const MAX_CLOSURE: usize = 400;

/// Structural load entities kept when no row was made of them.
fn structural(class: &str) -> bool {
    ACTIONS.contains(&class) || matches!(class, "IFCSTRUCTURALLOADGROUP" | "IFCSTRUCTURALLOADCASE")
}

pub(super) fn collect(f: &StepFile, rd: &mut Rd, u: &Units, pl: &Plan, warnings: &mut Vec<String>) -> Vec<Unit> {
    let si = loads::units(f, u.length);
    let k = [u.length, u.area, u.volume];
    let guid = |id: u32| f.str_at(id, 0).filter(|g| is_global_id(g)).map(str::to_string);
    let tok = |id: u32| guid(id).map(|g| format!("#G{g}"));
    let mut known: HashSet<&str> = pl.elems.iter().map(|e| e.guid.as_str()).collect();
    known.extend([pl.project_guid.as_str(), pl.site_guid.as_str(), pl.building_guid.as_str()]);
    known.extend(pl.meps.iter().map(|m| m.system_guid.as_str()));
    known.extend(pl.mep_ports.iter().filter(|p| p.kind.is_some()).map(|p| p.system_guid.as_str()));
    known.extend(pl.loads.done.iter().map(String::as_str));
    let mut mine: BTreeMap<u32, String> = f
        .iter()
        .filter(|(_, c)| CLASSES.contains(c) || structural(c))
        .filter_map(|(id, _)| guid(id).map(|g| (id, g)))
        .filter(|(_, g)| !known.contains(g.as_str()))
        .collect();
    // the export builds an assembly with parts anew; kept as well it would stand there twice
    let of = |class: &str, i: usize| -> Vec<(u32, u32)> {
        let rels = f.iter().filter(|(_, c)| *c == class);
        rels.filter_map(|(id, _)| Some((id, f.args(id).get(i)?.as_ref()?))).collect()
    };
    if mine.keys().any(|id| matches!(f.type_of(*id), Some(ASSEMBLY | ASSEMBLY_TYPE))) {
        let whole: HashSet<u32> = of("IFCRELAGGREGATES", 4).into_iter().map(|(_, parent)| parent).collect();
        mine.retain(|id, _| f.type_of(*id) != Some(ASSEMBLY) || !whole.contains(id));
        let used: HashSet<u32> = of("IFCRELDEFINESBYTYPE", 5)
            .into_iter()
            .filter(|(rel, _)| refs_of(f.args(*rel).get(4)).iter().any(|i| mine.contains_key(i)))
            .map(|(_, ty)| ty)
            .collect();
        mine.retain(|id, _| f.type_of(*id) != Some(ASSEMBLY_TYPE) || used.contains(id));
    }

    let mut out = vec![];
    let mut shapes = 0usize;
    for (&id, g) in &mine {
        let (Some(e), Some(class)) = (f.get(id), f.type_of(id)) else { continue };
        let a = f.args(id);
        let place = match a.get(5) {
            Some(Value::Ref(p)) if f.type_of(*p) == Some("IFCLOCALPLACEMENT") => Some(*p),
            _ => None,
        };
        let frame = place.and_then(|_| rd.product_frame(e).ok()).map(|fr| {
            [fr.o[0], fr.o[1], fr.o[2], fr.x[0], fr.x[1], fr.x[2], fr.z[0], fr.z[1], fr.z[2]]
        });
        let mut ents = vec![];
        let args: Vec<String> = a
            .iter()
            .enumerate()
            .skip(2)
            .map(|(i, v)| {
                if i == 5 && place.is_some() {
                    return "#P".to_string();
                }
                if ACTIONS.contains(&class) {
                    // the shape needs contexts and topology of the source file
                    if i == 6 {
                        shapes += usize::from(*v != Value::Null);
                        return "$".to_string();
                    }
                    if let (7, Value::Ref(load)) = (i, v) {
                        ents = closure(f, *load, k, Some((&si, &mut *warnings)));
                        return "#L1".to_string();
                    }
                }
                let mut v = v.clone();
                // the site's reference elevation is a plain length
                if class == "IFCSITE" && i == 11 {
                    if let Value::Real(x) = &mut v {
                        *x *= k[0];
                    }
                }
                ser(&v, &mut |_| None, k)
            })
            .collect();
        out.push(Unit { key: g.clone(), entity: true, class: class.to_string(), args, frame, ents });
    }
    if shapes > 0 {
        warnings.push(crate::words::said("io.w.ifcLoadShapesLeft", &[("n", &shapes.to_string())]));
    }

    let objects = |ids: Vec<u32>| -> Vec<u32> { ids.into_iter().filter(|i| guid(*i).is_some()).collect() };
    let list = |ids: &[u32]| format!("({})", ids.iter().filter_map(|i| tok(*i)).collect::<Vec<_>>().join(","));
    let ours = |ids: &[u32]| ids.iter().any(|i| mine.contains_key(i));
    let rels: Vec<u32> = f.iter().filter(|(_, c)| c.starts_with("IFCREL")).map(|(i, _)| i).collect();
    for rid in rels {
        let Some(class) = f.type_of(rid) else { continue };
        let a = f.args(rid);
        if a.len() < 6 {
            continue;
        }
        let name = ser(&a[2], &mut |_| None, k);
        let desc = ser(&a[3], &mut |_| None, k);
        // arguments after name and description; the root of the entities the relation needs
        let (args, root): (Vec<String>, Option<u32>) = match class {
            "IFCRELAGGREGATES" => {
                let Some(parent) = a[4].as_ref() else { continue };
                let kids = objects(refs_of(a.get(5)));
                if kids.is_empty() || !(mine.contains_key(&parent) || ours(&kids)) {
                    continue;
                }
                let Some(p) = tok(parent) else { continue };
                (vec![name, desc, p, list(&kids)], None)
            }
            "IFCRELCONTAINEDINSPATIALSTRUCTURE" => {
                let Some(into) = a[5].as_ref() else { continue };
                let items = objects(refs_of(a.get(4)));
                let items: Vec<u32> = if f.type_of(into) == Some("IFCBUILDINGSTOREY") {
                    // the model's levels hold the rest
                    items.into_iter().filter(|i| mine.contains_key(i)).collect()
                } else if mine.contains_key(&into)
                    || ours(&items)
                    || matches!(f.type_of(into), Some("IFCSITE" | "IFCSPACE" | "IFCBUILDING"))
                {
                    items
                } else {
                    vec![]
                };
                let Some(t) = tok(into) else { continue };
                if items.is_empty() {
                    continue;
                }
                (vec![name, desc, list(&items), t], None)
            }
            "IFCRELASSIGNSTOGROUP" => {
                let Some(group) = a.get(6).and_then(Value::as_ref) else { continue };
                let items = objects(refs_of(a.get(4)));
                let Some(t) = tok(group) else { continue };
                // a group made into a row keeps its source GlobalId: the kept actions stay in it
                let row = pl.loads.groups.contains(&group);
                let items: Vec<u32> = items.into_iter().filter(|i| !row || mine.contains_key(i)).collect();
                if items.is_empty() || !(row || mine.contains_key(&group)) {
                    continue;
                }
                let ty = ser(&a[5], &mut |_| None, k);
                (vec![name, desc, list(&items), ty, t], None)
            }
            "IFCRELDEFINESBYTYPE" => {
                let Some(ty) = a[5].as_ref() else { continue };
                let items = objects(refs_of(a.get(4)));
                let Some(t) = tok(ty) else { continue };
                if items.is_empty() || !(mine.contains_key(&ty) || ours(&items)) {
                    continue;
                }
                (vec![name, desc, list(&items), t], None)
            }
            "IFCRELDEFINESBYPROPERTIES" => {
                let Some(def) = a[5].as_ref() else { continue };
                let items: Vec<u32> =
                    objects(refs_of(a.get(4))).into_iter().filter(|i| mine.contains_key(i)).collect();
                if items.is_empty() {
                    continue;
                }
                (vec![name, desc, list(&items), "#L1".to_string()], Some(def))
            }
            "IFCRELASSOCIATESCLASSIFICATION" => {
                let Some(cls) = a[5].as_ref() else { continue };
                let items: Vec<u32> = objects(refs_of(a.get(4)))
                    .into_iter()
                    .filter(|i| {
                        mine.contains_key(i)
                            || matches!(f.type_of(*i), Some("IFCBUILDING" | "IFCSITE" | "IFCPROJECT"))
                    })
                    .collect();
                if items.is_empty() {
                    continue;
                }
                (vec![name, desc, list(&items), "#L1".to_string()], Some(cls))
            }
            "IFCRELCONNECTSSTRUCTURALACTIVITY" => {
                let (Some(on), Some(action)) = (a[4].as_ref(), a[5].as_ref()) else { continue };
                if !mine.contains_key(&action) {
                    continue;
                }
                // an element comes back under its GlobalId; an analysis member is not kept
                let element = f.type_of(on).is_some_and(|c| !c.starts_with("IFCSTRUCTURAL"));
                let (Some(on_tok), Some(t)) = (tok(on).filter(|_| element), tok(action)) else {
                    let title = |i: u32| f.str_at(i, 2).filter(|n| !n.is_empty()).map_or(format!("#{i}"), str::to_string);
                    warnings.push(crate::words::said("io.w.ifcLoadUnattached", &[("name", &title(action)), ("member", &title(on))]));
                    continue;
                };
                (vec![name, desc, on_tok, t], None)
            }
            _ => continue,
        };
        let ents = root.map(|r| closure(f, r, k, None)).unwrap_or_default();
        let key = guid(rid).unwrap_or_else(|| format!("#{rid}"));
        out.push(Unit { key, entity: false, class: class.to_string(), args, frame: None, ents });
    }
    out
}

/// `root` and what it refers to (not objects of the file, units, owner history): class and
/// arguments of each, `root` first. A reference between them is `#L<n>`.
fn closure(
    f: &StepFile,
    root: u32,
    k: [f64; 3],
    mut load: Option<(&loads::Units, &mut Vec<String>)>,
) -> Vec<(String, Vec<String>)> {
    let mut order = vec![root];
    let mut at: HashMap<u32, usize> = HashMap::from([(root, 1)]);
    let mut rows = vec![];
    let mut i = 0;
    while i < order.len() {
        let id = order[i];
        i += 1;
        let class = f.type_of(id).unwrap_or_default().to_string();
        let mut a = f.args(id).to_vec();
        let scale = match class.as_str() {
            "IFCQUANTITYLENGTH" => Some(k[0]),
            "IFCQUANTITYAREA" => Some(k[1]),
            "IFCQUANTITYVOLUME" => Some(k[2]),
            _ => None,
        };
        if let (Some(m), Some(v)) = (scale, a.get_mut(3)) {
            let x = match v {
                Value::Real(x) => Some(*x * m),
                Value::Int(n) => Some(*n as f64 * m),
                _ => None,
            };
            if let Some(x) = x {
                *v = Value::Real(x);
            }
        }
        if let Some((si, warnings)) = load.as_mut() {
            if !loads::to_si(&class, &mut a, si) {
                warnings.push(crate::words::said("io.w.ifcLoadValuesUnscaled", &[("name", &class)]));
            }
        }
        let row: Vec<String> = a
            .iter()
            .map(|v| {
                ser(
                    v,
                    &mut |r| {
                        if let Some(n) = at.get(&r) {
                            return Some(format!("#L{n}"));
                        }
                        let c = f.type_of(r)?;
                        let apart = c.contains("UNIT")
                            || c.starts_with("IFCOWNERHISTORY")
                            || c.starts_with("IFCPERSON")
                            || c.starts_with("IFCORGANIZATION")
                            || c.starts_with("IFCAPPLICATION");
                        if apart || f.str_at(r, 0).is_some_and(is_global_id) || order.len() >= MAX_CLOSURE {
                            return None;
                        }
                        order.push(r);
                        at.insert(r, order.len());
                        Some(format!("#L{}", order.len()))
                    },
                    k,
                )
            })
            .collect();
        rows.push((class, row));
    }
    rows
}
