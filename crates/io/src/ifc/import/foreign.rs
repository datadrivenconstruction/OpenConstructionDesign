// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What of a file the plan has no place for: entities of `foreign::CLASSES` the plan made
//! nothing of, their property sets, classifications and types, and the relations that reach
//! them (see `ifc::foreign`). Lengths, areas and volumes are stored in SI.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::props::Units;
use super::{Plan, Rd};
use crate::ifc::foreign::{ser, Unit, CLASSES};
use crate::ifc::reader::{refs_of, StepFile, Value};
use crate::ifc::step::is_global_id;

/// Most entities one property set or classification may pull in.
const MAX_CLOSURE: usize = 400;

pub(super) fn collect(f: &StepFile, rd: &mut Rd, u: &Units, pl: &Plan) -> Vec<Unit> {
    let k = [u.length, u.area, u.volume];
    let guid = |id: u32| f.str_at(id, 0).filter(|g| is_global_id(g)).map(str::to_string);
    let tok = |id: u32| guid(id).map(|g| format!("#G{g}"));
    let mut known: HashSet<&str> = pl.elems.iter().map(|e| e.guid.as_str()).collect();
    known.extend([pl.project_guid.as_str(), pl.site_guid.as_str(), pl.building_guid.as_str()]);
    known.extend(pl.meps.iter().map(|m| m.system_guid.as_str()));
    let mine: BTreeMap<u32, String> = f
        .iter()
        .filter(|(_, c)| CLASSES.contains(c))
        .filter_map(|(id, _)| guid(id).map(|g| (id, g)))
        .filter(|(_, g)| !known.contains(g.as_str()))
        .collect();

    let mut out = vec![];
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
        let args: Vec<String> = a
            .iter()
            .enumerate()
            .skip(2)
            .map(|(i, v)| {
                if i == 5 && place.is_some() {
                    return "#P".to_string();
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
        out.push(Unit { key: g.clone(), entity: true, class: class.to_string(), args, frame, ents: vec![] });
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
                if items.is_empty() || !mine.contains_key(&group) {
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
            _ => continue,
        };
        let ents = root.map(|r| closure(f, r, k)).unwrap_or_default();
        let key = guid(rid).unwrap_or_else(|| format!("#{rid}"));
        out.push(Unit { key, entity: false, class: class.to_string(), args, frame: None, ents });
    }
    out
}

/// `root` and what it refers to (not objects of the file, units, owner history): class and
/// arguments of each, `root` first. A reference between them is `#L<n>`.
fn closure(f: &StepFile, root: u32, k: [f64; 3]) -> Vec<(String, Vec<String>)> {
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
