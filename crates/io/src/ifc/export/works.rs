// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Recipes of a component as IFC cost data: one IfcCostItem per recipe variant (its status, the
//! quantity of the variant and the work ids), one IfcLaborResource / IfcConstructionMaterialResource /
//! IfcConstructionEquipmentResource per resource, each linked to the item by IfcRelAssignsToControl;
//! the item is linked the same way to the component. No prices: the file holds none.
use ddc_geom::component::recipe::{Recipe, ResKind};
use ddc_geom::component::{expr, Resolved};

use super::super::step::{list, r, real, text};
use super::{s, Ctx, NONE};

/// Quantity entity and value in IFC units (SI) for a recipe unit.
fn quantity(unit: &str, v: f64) -> (&'static str, f64) {
    match unit {
        "m" => ("IFCQUANTITYLENGTH", v),
        "m2" => ("IFCQUANTITYAREA", v),
        "m3" => ("IFCQUANTITYVOLUME", v),
        "l" => ("IFCQUANTITYVOLUME", v / 1000.0),
        "kg" => ("IFCQUANTITYWEIGHT", v),
        "t" => ("IFCQUANTITYWEIGHT", v * 1000.0),
        "h" => ("IFCQUANTITYTIME", v * 3600.0),
        _ => ("IFCQUANTITYCOUNT", v),
    }
}

fn qty(c: &mut Ctx, name: &str, unit: &str, v: f64) -> u32 {
    let (ent, v) = quantity(unit, v);
    // a count is a whole number in the schema
    let value = if ent == "IFCQUANTITYCOUNT" { (v.round() as i64).to_string() } else { real(v) };
    c.s.add(ent, &[text(name), s(NONE), s(NONE), value, s(NONE)])
}

/// Quantity of the variant for this instance; 0 when the formula does not evaluate.
fn base_qty(rc: &Recipe, res: &Resolved) -> f64 {
    let env = |n: &str| res.nums.get(n).copied();
    expr::parse(&rc.qty_base).ok().and_then(|e| e.eval(&env).ok()).map_or(0.0, |q| q.v)
}

/// Writes the cost data of component `id` (product `ent`); nothing when it has no recipe.
pub(super) fn write(c: &mut Ctx, id: i64, ent: u32, recipes: &[Recipe], res: &Resolved) {
    for (k, rc) in recipes.iter().enumerate() {
        let key = id * 1000 + k as i64; // a family has far fewer than 1000 variants and resources
        let q = qty(c, &rc.variant, &rc.qty_unit, base_qty(rc, res));
        let works = rc.works.iter().map(|w| w.id.as_str()).collect::<Vec<_>>().join(" ");
        let item = c.rooted(
            "IFCCOSTITEM",
            "comp-cost",
            key,
            &rc.variant,
            &[text(rc.status.name()), text(&works), s(".NOTDEFINED."), s(NONE), list(&[q])],
        );
        let mut parts = vec![];
        for (j, x) in rc.resources.iter().enumerate() {
            let (class, pre) = match x.kind {
                ResKind::Labour => ("IFCLABORRESOURCE", ".NOTDEFINED."),
                ResKind::Material => ("IFCCONSTRUCTIONMATERIALRESOURCE", ".NOTDEFINED."),
                ResKind::Machine => ("IFCCONSTRUCTIONEQUIPMENTRESOURCE", ".NOTDEFINED."),
            };
            let bq = qty(c, "BaseQuantity", &x.unit, x.qty_per_unit);
            let res_ent = c.rooted(
                class,
                "comp-res",
                key * 1000 + j as i64,
                &x.id,
                &[s(NONE), text(&x.id), s(NONE), s(NONE), s(NONE), r(bq), s(pre)],
            );
            parts.push(res_ent);
        }
        if !parts.is_empty() {
            c.rel("IFCRELASSIGNSTOCONTROL", "comp-cost-res", key, &[list(&parts), s(NONE), r(item)]);
        }
        c.rel("IFCRELASSIGNSTOCONTROL", "comp-cost-rel", key, &[list(&[ent]), s(NONE), r(item)]);
    }
}
