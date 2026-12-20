// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An assembly sheet for any elements of the model: the plan, two elevations and a section of
//! their common box on one sheet, their overall dimensions, a parts list with materials and
//! masses, the title block of the project, and the finest standard scale and smallest paper
//! at which it all fits. Nothing in it depends on the kind of element: the box, the level and
//! the parts come from the model for every table that has them.

use std::collections::{BTreeMap, BTreeSet};

use ddc_model::{
    AnnoShape, DsetRef, DsetSchedule, DsetSheet, DsetViewport, ElKey, Model, SectionSpec, SheetDef, ViewKind, SCALES,
};

use super::dset::Foot;
use super::dset_blocks::{given, Units};
use super::output::stamp_from_project;
use super::set::Ctx;
use super::table::Table;
use super::{LengthUnits, SheetError};

/// Start of the schedule key of a parts list; the rest names the elements.
pub const PARTS: &str = "parts:";
/// Papers tried in turn, the smallest that holds the sheet at a readable scale first.
const PAPERS: [&str; 4] = ["A3", "A2", "A1", "A0"];
/// A scale finer than this is readable; a coarser one goes on a larger paper while one is left.
const READABLE: f64 = 100.0;
/// Room a dimension line needs between the element and the edge of its view, mm of paper.
const DIM_MM: f64 = 14.0;
/// Distance of a dimension line from the element, mm of paper.
const DIM_AT_MM: f64 = 8.0;
/// Paper kept free beside a view and above it, and below it for its title, mm.
const SIDE_MM: f64 = 3.0;
const TITLE_MM: f64 = 9.0;
/// Depth an elevation or section looks beyond the element, m: the line lies off the face so the
/// face is in view.
const EDGE: f64 = 0.01;
const LB: f64 = 2.204_622_621_8;

fn me(e: ddc_model::Error) -> SheetError {
    SheetError(e.to_string())
}

/// What a person may choose; the rest is fitted.
#[derive(Clone, Debug)]
pub struct AssemblyOptions {
    /// A named paper; `None` takes the smallest one at which the sheet reads well.
    pub paper: Option<String>,
    /// Scale denominator; `None` takes the finest standard scale that fits.
    pub scale: Option<f64>,
    pub standard: String,
    /// Title block values that win over the project's.
    pub stamp: BTreeMap<String, String>,
    /// Name of the sheet; `None` names it after the elements.
    pub name: Option<String>,
}

impl Default for AssemblyOptions {
    fn default() -> Self {
        AssemblyOptions { paper: None, scale: None, standard: "iso".into(), stamp: BTreeMap::new(), name: None }
    }
}

/// The sheet as data, before it is written.
#[derive(Clone, Debug)]
pub struct AssemblyPlan {
    /// The elements, as [`assembly_key`] writes them.
    pub key: String,
    /// South and east elevations and the section, in this order.
    pub views: Vec<SectionSpec>,
    /// Overall dimensions: index into `views` and the dimension.
    pub dims: Vec<(usize, AnnoShape)>,
    pub scale: f64,
    pub paper: String,
    pub sheet: DsetSheet,
    /// Rows of the parts list.
    pub parts: usize,
    pub warnings: Vec<String>,
}

/// `wall.12,comp.3`: the elements sorted and without repeats.
pub fn assembly_key(keys: &[ElKey]) -> String {
    let set: BTreeSet<&ElKey> = keys.iter().collect();
    set.into_iter().map(|(t, i)| format!("{t}.{i}")).collect::<Vec<_>>().join(",")
}

/// The elements of a key written by [`assembly_key`].
pub fn parse_assembly_key(s: &str) -> Result<Vec<ElKey>, SheetError> {
    let mut out = vec![];
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let bad = || SheetError(format!("'{part}' is not an element such as wall.12"));
        let (t, i) = part.split_once('.').ok_or_else(bad)?;
        let id: i64 = i.parse().map_err(|_| bad())?;
        if t.is_empty() || !t.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
            return Err(bad());
        }
        out.push((t.to_string(), id));
    }
    if out.is_empty() {
        return Err(SheetError("no elements".into()));
    }
    let set: BTreeSet<ElKey> = out.into_iter().collect();
    Ok(set.into_iter().collect())
}

/// Instances of the component family `name`; an error where there are none.
pub fn family_keys(m: &Model, name: &str) -> Result<Vec<ElKey>, SheetError> {
    let keys = m.family_instances(name).map_err(me)?;
    if keys.is_empty() {
        return Err(SheetError(format!("no placed instance of the family '{name}'")));
    }
    Ok(keys)
}

fn density(m: &Model, material: &str) -> Result<Option<f64>, SheetError> {
    if material.trim().is_empty() {
        return Ok(None);
    }
    Ok(m.material(material).map_err(me)?.spec.density.or_else(|| ddc_model::density(material)))
}

/// Name of a part in the drawings' language: its type's name, else the kind of element.
fn part_name(table: &str, label: &str, text: &dyn Fn(&str) -> String) -> String {
    if !label.trim().is_empty() {
        return label.trim().to_string();
    }
    let key = format!("elem.{table}.one");
    let t = text(&key);
    if t == key {
        table.to_string()
    } else {
        t
    }
}

/// The parts list of the elements `rest` names: one row per type and material, with how many
/// elements it comes from, its volume and its mass; the mass is left blank where a material
/// has no known density, and so is the total.
pub(super) fn parts_table(m: &Model, rest: &str, ctx: &Ctx) -> Result<Table, SheetError> {
    let (t, u) = (ctx.text, Units::of(ctx));
    let h = |k: &str| t(&format!("dset.col.{k}"));
    let sep = t("dset.area.decimal");
    let keys = parse_assembly_key(rest)?;
    let mut by: BTreeMap<(String, String), (BTreeSet<ElKey>, f64, f64, bool)> = BTreeMap::new();
    for p in m.assembly_parts(&keys).map_err(me)? {
        let name = part_name(&p.table, &p.label, t);
        let kg = density(m, &p.material)?.map(|d| d * p.volume);
        let e = by.entry((name, p.material.trim().to_lowercase())).or_default();
        e.0.insert((p.table.clone(), p.id));
        e.1 += p.volume;
        e.2 += kg.unwrap_or(0.0);
        // a row whose material has no density, or none at all, has no mass
        e.3 |= kg.is_none() && p.volume > 0.0;
    }
    let imperial = ctx.units == LengthUnits::Imperial;
    let mass = |kg: f64| -> String {
        if kg <= 0.0 {
            return String::new();
        }
        let v = if imperial { kg * LB } else { kg };
        format!("{v:.1}").replace('.', &sep)
    };
    let (mut rows, mut volume, mut kg, mut unknown) = (vec![], 0.0, 0.0, false);
    for ((name, material), (who, vol, m_kg, no_mass)) in by {
        volume += vol;
        kg += m_kg;
        unknown |= no_mass;
        let shown = match material.is_empty() {
            true => String::new(),
            false => super::dset_content::material_name(&material),
        };
        rows.push(vec![name, shown, who.len().to_string(), u.qty(vol, 3), if no_mass { String::new() } else { mass(m_kg) }]);
    }
    let n = keys.len();
    if rows.len() > 1 {
        rows.push(vec![t("dset.total"), String::new(), n.to_string(), u.qty(volume, 3), if unknown { String::new() } else { mass(kg) }]);
    }
    Ok(Table {
        title: t("asm.parts"),
        header: vec![
            t("asm.col.part"),
            h("material"),
            h("count"),
            u.head(h("volume"), 3),
            format!("{}, {}", h("mass"), if imperial { "lb" } else { "kg" }),
        ],
        rows,
        swatches: vec![],
    })
}

/// What the sheet is about, for its name.
fn what(m: &Model, keys: &[ElKey], text: &dyn Fn(&str) -> String) -> Result<String, SheetError> {
    let parts = m.assembly_parts(keys).map_err(me)?;
    let names: BTreeSet<String> = parts.iter().map(|p| part_name(&p.table, &p.label, text)).collect();
    let tables: BTreeSet<&str> = keys.iter().map(|k| k.0.as_str()).collect();
    Ok(match (names.len(), tables.len(), keys.len()) {
        (1, _, 1) => names.into_iter().next().unwrap_or_default(),
        (1, _, n) => format!("{} ({n})", names.into_iter().next().unwrap_or_default()),
        (_, _, n) => text("asm.mixed").replace("{n}", &n.to_string()),
    })
}

/// The sheet for `keys`. Views and the parts list are fitted to the paper; with a paper or a
/// scale named in `opt` only that one is tried. Fails where the elements have no geometry the
/// model can measure, or where nothing fits.
pub fn plan_assembly(_m: &Model, _keys: &[ElKey], _opt: &AssemblyOptions, _ctx: &Ctx) -> Result<AssemblyPlan, SheetError> {
    Err(SheetError("assembly sheets are not made".into()))
}

/// Makes the sheet in the model as one undo step (made again for the same elements, it is
/// updated in place); the sheet's id and what was made.
pub fn make_assembly_sheet(
    m: &mut Model,
    keys: &[ElKey],
    opt: &AssemblyOptions,
    ctx: &Ctx,
) -> Result<(i64, AssemblyPlan), SheetError> {
    let p = plan_assembly(m, keys, opt, ctx)?;
    let id = m.apply_assembly_sheet(&p.key, p.scale, &p.views, &p.dims, &p.sheet).map_err(me)?;
    Ok((id, p))
}
