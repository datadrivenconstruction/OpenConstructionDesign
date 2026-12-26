// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! An assembly sheet for any elements of the model: the plan, two elevations and a section of
//! their common box on one sheet, their overall dimensions, a parts list with materials and
//! masses, the title block of the project, and the finest standard scale and smallest paper
//! at which it all fits. Nothing in it depends on the kind of element: the box, the level and
//! the parts come from the model for every table that has them.

use std::collections::{BTreeMap, BTreeSet};

use ddc_model::{
    AnnoShape, DsetRef, DsetSchedule, DsetSheet, DsetViewport, ElKey, Model, SectionSpec, SheetDef, Side, ViewKind, ViewPrim,
    View3dCamera, View3dSpec, SCALES,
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
const DIM_MM: f64 = 18.0;
/// Room kept at the other sides of a view, mm of paper.
const RIM_MM: f64 = 4.0;
/// Distance of a dimension line from the element, mm of paper.
const DIM_AT_MM: f64 = 8.0;
/// Paper kept free beside a view and above it, and below it for its title, mm.
const SIDE_MM: f64 = 3.0;
const TITLE_MM: f64 = 9.0;
/// Depth an elevation or section looks beyond the element, m: the line lies off the face so the
/// face is in view.
const EDGE: f64 = 0.01;
const LB: f64 = 2.204_622_621_8;
/// The eye of the isometric view: from the south-west, down at the angle of the true isometric.
pub(super) const ISO_YAW: f64 = -3.0 * std::f64::consts::FRAC_PI_4;
pub(super) const ISO_PITCH: f64 = 0.615_479_708_670_387_4;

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
    /// The 3D view of the elements, where the sheet's centre and its title are: the isometric
    /// drawing beside the others, `None` where the elements draw no lines in 3D.
    pub iso: Option<AssemblyIso>,
    pub warnings: Vec<String>,
}

/// The isometric view of an assembly sheet.
#[derive(Clone, Debug)]
pub struct AssemblyIso {
    pub spec: View3dSpec,
    /// Centre of the drawing on the sheet, mm.
    pub center: (f64, f64),
    pub title: String,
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

/// The elements an assembly sheet was made for; `None` for any other sheet.
pub(super) fn sheet_elements(m: &Model, sheet: i64) -> Result<Option<BTreeSet<ElKey>>, SheetError> {
    // a sheet that is not in the model yet (a plan being fitted) has no such field
    let Ok(def) = m.sheet(sheet) else { return Ok(None) };
    let Some(key) = def.fields.get(ddc_model::ASSEMBLY_FIELD) else { return Ok(None) };
    let Ok(keys) = parse_assembly_key(key) else { return Ok(None) };
    // what is hosted by the chosen elements belongs to them
    Ok(Some(m.with_dependents(&keys.into_iter().collect()).map_err(me)?))
}

/// The overall dimensions of a plan drawn within `bb`: its width below and its depth beside.
pub(super) fn overall_dims(bb: [f64; 4]) -> Vec<ViewPrim> {
    let [x0, y0, x1, y1] = bb;
    if !(x1 > x0 && y1 > y0) {
        return vec![];
    }
    vec![
        ViewPrim::Dim { side: Side::South, chain: 0, a: (x0, y0), b: (x1, y0), value: x1 - x0 },
        ViewPrim::Dim { side: Side::West, chain: 0, a: (x0, y0), b: (x0, y1), value: y1 - y0 },
    ]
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
    let mut by: BTreeMap<(String, String), (BTreeSet<ElKey>, f64, f64, bool, BTreeSet<String>)> = BTreeMap::new();
    for p in m.assembly_parts(&keys).map_err(me)? {
        let name = part_name(&p.table, &p.label, t);
        let d = density(m, &p.material)?;
        let kg = d.map(|d| d * p.volume);
        let note = d.and_then(|d| crate::words::density_note(m, &p.material, d, ctx.units == LengthUnits::Imperial, t));
        let e = by.entry((name, p.material.trim().to_lowercase())).or_default();
        e.0.insert((p.table.clone(), p.id));
        e.1 += p.volume;
        e.2 += kg.unwrap_or(0.0);
        // a row whose material has no density, or none at all, has no mass
        e.3 |= kg.is_none() && p.volume > 0.0;
        e.4.extend(note);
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
    for ((name, material), (who, vol, m_kg, no_mass, notes)) in by {
        volume += vol;
        kg += m_kg;
        unknown |= no_mass;
        let shown = match material.is_empty() {
            true => String::new(),
            false => super::dset_content::material_name(&material),
        };
        rows.push(vec![name, shown, who.len().to_string(), u.qty(vol, 3), if no_mass { String::new() } else { mass(m_kg) }, notes.into_iter().collect::<Vec<_>>().join("; ")]);
    }
    let n = keys.len();
    if rows.len() > 1 {
        rows.push(vec![t("dset.total"), String::new(), n.to_string(), u.qty(volume, 3), if unknown { String::new() } else { mass(kg) }, String::new()]);
    }
    Ok(Table {
        title: t("asm.parts"),
        header: vec![
            t("asm.col.part"),
            h("material"),
            h("count"),
            u.head(h("volume"), 3),
            format!("{}, {}", h("mass"), if imperial { "lb" } else { "kg" }),
            t("view_gfx.mat.density"),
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

/// What a view keeps free about the elements it shows.
#[derive(Clone, Copy)]
enum Room {
    /// Dimension lines at the left and foot, a rim at the others.
    Side,
    /// As `Side`, and the dimension room at the top too.
    Plan,
    /// This much on every side, m.
    Own(f64),
}

/// The sheet for `keys`. Views and the parts list are fitted to the paper; with a paper or a
/// scale named in `opt` only that one is tried. Fails where the elements have no geometry the
/// model can measure, or where nothing fits.
pub fn plan_assembly(m: &Model, keys: &[ElKey], opt: &AssemblyOptions, ctx: &Ctx) -> Result<AssemblyPlan, SheetError> {
    let keys = parse_assembly_key(&assembly_key(keys))?;
    let key = assembly_key(&keys);
    // a sheet of these made before families had their own layout stays as it was made
    let kept = m.sheets().map_err(me)?.iter().any(|(_, s)| {
        s.fields.get(ddc_model::ASSEMBLY_FIELD) == Some(&key) && !s.fields.contains_key(super::family_sheet::FAMILY_FIELD)
    });
    if !kept {
        if let Some(s) = super::family_sheet::subject(m, &keys)? {
            return super::family_sheet::plan(m, &s, key, opt, ctx);
        }
    }
    let text = ctx.text;
    let bx = m
        .assembly_box(&keys)
        .map_err(me)?
        .ok_or_else(|| SheetError("the elements have no geometry to draw".into()))?;
    let [x0, y0, z0, x1, y1, z1] = bx;
    let (w, d, h) = (x1 - x0, y1 - y0, z1 - z0);
    let biggest = w.max(d).max(h).max(1e-3);
    let mid = (z0 + z1) / 2.0;
    let level = m
        .level_at_height(mid)
        .map_err(me)?
        .ok_or_else(|| SheetError("the project has no level".into()))?;
    let levels = m.level_list().map_err(me)?;
    let (level_name, level_z) = levels.iter().find(|l| l.0 == level).map(|l| (l.1.clone(), l.2)).unwrap_or_default();
    let cut = (mid - level_z).max(0.01);

    let mut project = m.project_fields().map_err(me)?;
    project.retain(|k, v| given(k, v, text));
    project.extend(opt.stamp.iter().filter(|(_, v)| !v.trim().is_empty()).map(|(k, v)| (k.clone(), v.trim().to_string())));
    let name = match opt.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => text("asm.sheet").replace("{what}", &what(m, &keys, text)?),
    };
    let def = |paper: &str| SheetDef {
        number: String::new(),
        name: name.clone(),
        paper: paper.to_string(),
        landscape: true,
        standard: opt.standard.clone(),
        fields: stamp_from_project(&opt.standard, &project),
    };

    let pkey = format!("{PARTS}{key}");
    let table = parts_table(m, &key, ctx)?;
    let parts = table.rows.len();
    let tag = match keys.len() {
        1 => format!("{}.{}", keys[0].0, keys[0].1),
        n => format!("{}.{}+{}", keys[0].0, keys[0].1, n - 1),
    };
    // the isometric view, drawn of the elements alone: its size on the paper is known before it is saved
    let only: BTreeSet<ElKey> = m.with_dependents(&keys.iter().cloned().collect()).map_err(me)?;
    let iso_spec = View3dSpec {
        name: format!("{tag} 3D"),
        camera: View3dCamera {
            target: [(x0 + x1) / 2.0, (y0 + y1) / 2.0, mid],
            yaw: ISO_YAW,
            pitch: ISO_PITCH,
            distance: 4.0 * biggest,
            ortho: true,
            ..View3dCamera::default()
        },
        style: "hidden_line".into(),
        ..View3dSpec::default()
    };
    let iso_box = m
        .draw_view3d_spec(&iso_spec, Some(&only))
        .ok()
        .map(|d| d.bbox)
        .filter(|b| b.iter().all(|v| v.is_finite()) && b[2] > b[0] && b[3] > b[1]);
    // plan, south elevation, east elevation, section, isometric: width and height of what each
    // shows, m, and the room kept around it where it is not the dimension room
    let mut shown: Vec<(f64, f64, Room)> = vec![(w, d, Room::Plan), (w, h, Room::Side), (d, h, Room::Side), (w, h, Room::Side)];
    if let Some(b) = iso_box {
        shown.push((b[2] - b[0], b[3] - b[1], Room::Own(0.05 * biggest)));
    }
    // room for the dimension lines at the left and foot of a view; the other sides keep little
    let pad_at = |s: f64| (0.1 * biggest).max(DIM_MM * s / 1000.0);
    let rim_at = |s: f64| (0.03 * biggest).max(RIM_MM * s / 1000.0);
    let feet_at = |s: f64| -> Vec<Foot> {
        shown
            .iter()
            .map(|(a, b, room)| {
                let (rx, ry) = match room {
                    Room::Side => (pad_at(s) + rim_at(s), pad_at(s) + rim_at(s)),
                    // a door swings out of the plan on either side of its wall
                    Room::Plan => (pad_at(s) + rim_at(s), 2.0 * pad_at(s)),
                    Room::Own(p) => (2.0 * p, 2.0 * p),
                };
                let (pw, ph) = ((a + rx) * 1000.0 / s, (b + ry) * 1000.0 / s);
                Foot { l: pw / 2.0 + SIDE_MM, r: pw / 2.0 + SIDE_MM, b: ph / 2.0 + TITLE_MM, t: ph / 2.0 + SIDE_MM }
            })
            .collect()
    };

    let papers: Vec<String> = match &opt.paper {
        Some(p) => vec![p.clone()],
        None => PAPERS.iter().map(|p| p.to_string()).collect(),
    };
    let scales: Vec<f64> = match opt.scale {
        Some(s) if s > 0.0 && s.is_finite() => vec![s],
        Some(s) => return Err(SheetError(format!("scale 1:{s} is not a scale"))),
        None => SCALES.to_vec(),
    };
    let mut chosen: Option<(String, f64, super::arrange::Page)> = None;
    'papers: for (n, paper) in papers.iter().enumerate() {
        let sheet = def(paper);
        for &s in &scales {
            let pages = super::arrange::arrange(m, &sheet, &feet_at(s), &[(pkey.clone(), table.clone())], text)?;
            let whole = pages.len() == 1 && pages[0].tables.len() == 1 && pages[0].tables[0].0 == pkey;
            if !whole {
                continue;
            }
            let page = pages.into_iter().next().unwrap_or_default();
            let last = n + 1 == papers.len();
            chosen = Some((paper.clone(), s, page));
            if s <= READABLE || last || opt.scale.is_some() {
                break 'papers;
            }
            // too coarse here: a larger paper may keep it readable; this stays the fallback
            break;
        }
    }
    let Some((paper, scale, page)) = chosen else {
        return Err(SheetError("the elements do not fit on the sheet at any scale".into()));
    };

    let (pad, rim) = (pad_at(scale), rim_at(scale));
    let section = |name: &str, a: (f64, f64), b: (f64, f64), depth: f64, kind: ViewKind| SectionSpec {
        kind,
        name: format!("{tag} {name}"),
        a,
        b,
        depth,
        far_clip: true,
        steps: vec![],
    };
    let cy = (y0 + y1) / 2.0;
    let views = vec![
        section("South", (x0 - pad, y0 - EDGE), (x1 + rim, y0 - EDGE), d + 2.0 * EDGE, ViewKind::Elevation),
        section("East", (x1 + EDGE, y0 - pad), (x1 + EDGE, y1 + rim), w + 2.0 * EDGE, ViewKind::Elevation),
        section("Section", (x0 - pad, cy), (x1 + rim, cy), (y1 - cy) + EDGE, ViewKind::Section),
    ];
    let level_title = text("dset.title.plan").replace("{level}", &level_name);
    let across = |l: f64| [0.0, z0 - pad, pad + l + rim, z1 + rim];
    let vp = |view: DsetRef, crop: [f64; 4], title: String, k: usize| DsetViewport {
        view,
        scale,
        center: page.views.iter().find(|v| v.0 == k).map(|v| v.1).unwrap_or((0.0, 0.0)),
        crop: Some(crop),
        title,
    };
    let viewports = vec![
        vp(DsetRef::Plan { level, cut }, [x0 - pad, y0 - pad, x1 + rim, y1 + pad], level_title, 0),
        vp(DsetRef::Def(0), across(w), text("dset.title.elevation_south"), 1),
        vp(DsetRef::Def(1), across(d), text("dset.title.elevation_east"), 2),
        vp(DsetRef::Def(2), across(w), text("dset.title.section").replace("{name}", "A-A"), 3),
    ];
    let off = DIM_AT_MM * scale / 1000.0;
    let mut dims = vec![];
    for (view, len) in [(0usize, w), (1, d), (2, w)] {
        dims.push((view, AnnoShape::Dims { pts: vec![(pad, z0), (pad + len, z0)], at: (pad, z0 - off) }));
        dims.push((view, AnnoShape::Dims { pts: vec![(pad, z0), (pad, z1)], at: (pad - off, z0) }));
    }
    let pos = page.tables.first().map(|t| t.1).unwrap_or((0.0, 0.0));
    let sheet = DsetSheet {
        key: "assembly".into(),
        def: def(&paper),
        viewports,
        schedules: vec![DsetSchedule { key: pkey, pos, max_h: 0.0 }],
    };
    let iso = iso_box.and_then(|_| {
        let center = page.views.iter().find(|v| v.0 == 4)?.1;
        Some(AssemblyIso { spec: iso_spec, center, title: text("asm.iso") })
    });
    Ok(AssemblyPlan { key, views, dims, scale, paper, sheet, parts, iso, warnings: vec![] })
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
    let id = m.apply_assembly_sheet(&p.key, p.scale, &p.views, &p.dims, &p.sheet, p.iso.as_ref().map(|i| (&i.spec, i.center, i.title.as_str()))).map_err(me)?;
    Ok((id, p))
}
