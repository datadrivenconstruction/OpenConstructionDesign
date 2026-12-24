// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Wall types no wall uses: an IfcWallType with the type's layer set, so the library of the
//! project survives a round trip. Types with walls are written by `elem_types`.

use std::cell::RefCell;
use std::collections::BTreeMap;

use ddc_model::Model;

use super::super::step::{list, r};
use super::{comp_types, family_exact, s, Ctx, Geo, IfcOptions, IfcSchema, NONE};

thread_local! {
    // the type whose object `component_types` writes; unset in a project export
    static LONE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// An IFC file with one family type as a type object (geometry, colours, type values) and no
/// placed element. A family without types gives one named after the family.
pub fn export_family_type(def: &str, ty: Option<&str>, schema: IfcSchema) -> Result<String, String> {
    let mut m = Model::open(":memory:").map_err(|e| e.to_string())?;
    let id = m.load_family(def).map_err(|e| e.to_string())?;
    let mut types = m.comp_types(id).map_err(|e| e.to_string())?;
    if types.is_empty() {
        let name = m.family(id).map_err(|e| e.to_string())?.name;
        let t = m.add_comp_type(id, &name, &[]).map_err(|e| e.to_string())?;
        types.push((t, name));
    }
    let name = match ty {
        Some(t) => types.iter().find(|x| x.1 == t).ok_or_else(|| format!("no type {t}"))?.1.clone(),
        None => types[0].1.clone(),
    };
    LONE.with(|l| *l.borrow_mut() = Some(name));
    let out = super::export_ifc_with(&m, &IfcOptions { schema, ..Default::default() });
    LONE.with(|l| *l.borrow_mut() = None);
    out.map(|(text, _)| text)
}

/// The representation map of the type asked from [`export_family_type`].
pub(super) fn component_types(
    c: &mut Ctx,
    g: &Geo,
    model: &Model,
    out: &mut BTreeMap<i64, comp_types::Members>,
) -> Result<(), String> {
    let Some(name) = LONE.with(|l| l.borrow().clone()).filter(|_| false) else { return Ok(()) };
    for (fid, _) in model.families().map_err(|e| e.to_string())? {
        let fam = model.family(fid).map_err(|e| e.to_string())?;
        for (ty, _) in model.comp_types(fid).map_err(|e| e.to_string())?.into_iter().filter(|t| t.1 == name) {
            let values = model.comp_type_values(ty).map_err(|e| e.to_string())?;
            let res = fam.resolve(&values, &[]).map_err(|e| e.to_string())?;
            let built = fam.build(&res, ddc_model::Lod::Fine).map_err(|e| e.to_string())?;
            let map = family_exact::map(c, g, fam.exact_bodies(&res, ddc_model::Lod::Fine), &built);
            out.insert(ty, comp_types::Members { members: vec![], map: Some(map) });
        }
    }
    Ok(())
}

/// `layer_sets` maps a wall type id to its IfcMaterialLayerSet.
pub(super) fn write(c: &mut Ctx, model: &Model, layer_sets: &BTreeMap<i64, (u32, f64)>) -> Result<(), String> {
    let mut q = model
        .sql()
        .prepare("SELECT id, name FROM wall_type WHERE id NOT IN (SELECT wtype FROM wall) ORDER BY id")
        .map_err(|e| e.to_string())?;
    let rows = q
        .query_map([], |x| Ok((x.get::<_, i64>(0)?, x.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    for (ty, name) in rows {
        let Some(&(set, _)) = layer_sets.get(&ty) else { continue };
        // ApplicableOccurrence, HasPropertySets, RepresentationMaps, Tag, ElementType, PredefinedType
        let obj = c.rooted(
            "IFCWALLTYPE",
            "wall-type",
            ty,
            &name,
            &[s(NONE), s(NONE), s(NONE), s(NONE), s(NONE), ".STANDARD.".into()],
        );
        c.rel("IFCRELASSOCIATESMATERIAL", "wall-type-mat", ty, &[list(&[obj]), r(set)]);
    }
    Ok(())
}
