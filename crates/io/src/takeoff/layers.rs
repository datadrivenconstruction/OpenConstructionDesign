// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One row per material layer of walls, slabs, roofs and ceilings (format [`LAYERS_FORMAT`]).
//!
//! `elements.parquet` keeps one material per element (its thickest layer). The estimate needs
//! every layer: plaster, insulation and masonry are different cost items. Layer volumes are the
//! values the schedules read (`wall_qty`, `slab_qty`, `roof_qty`, `ceiling_qty`); the net area
//! of a wall layer is the wall face minus its openings, the area of a slab layer is the area the
//! quantity table holds (holes already taken out). The rows travel in `props` of the element row
//! as the JSON text `DDC_Layers`; `ddc-elements/1` itself gains no column.

use std::collections::hash_map::{Entry, HashMap};

use ddc_model::{LayerFn, Model};
use serde_json::json;

use super::cost_map::{quantity_for_unit, CostMatch, CostTable};
use super::{f, has_table, i, run, s};

/// Version of the layer row layout; bump when a field is added, renamed or changes meaning.
pub const LAYERS_FORMAT: &str = "ddc-element-layers/4";

/// Name of the `props` key that carries the layer rows of one element.
pub const LAYERS_PROP: &str = "DDC_Layers";

/// A layer with the (table, id) of its element.
pub type ElementLayer = ((String, i64), LayerRow);

/// One layer of one element.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerRow {
    pub element_key: String,
    /// `Wall`, `Slab`, `Roof` or `Ceiling`.
    pub element_type: String,
    pub storey: Option<String>,
    /// Name of the wall or slab type.
    pub type_name: String,
    /// Position in the type, 0 is the first layer of the type.
    pub layer_index: i64,
    pub material: String,
    /// `structure`, `insulation`, `membrane`, `covering` or `other`; `None` when not known.
    pub function: Option<String>,
    /// Where `function` comes from: `stored` in the type or `guessed` from the material.
    pub function_source: Option<String>,
    pub thickness_m: f64,
    pub area_net_m2: f64,
    pub volume_m3: f64,
    /// Volume times the density of the material; `None` without a density.
    pub mass_kg: Option<f64>,
    /// Suggested cost item from the material text (`cost_map`); for the workbook, never exported to the ERP.
    pub cost: Option<CostSuggestion>,
}

/// A cost item suggested for a layer or an element, with the quantity its unit asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct CostSuggestion {
    pub code: String,
    pub name: String,
    pub unit: String,
    /// `code` or `words`.
    pub by: String,
    pub qty: Option<f64>,
}

impl CostSuggestion {
    pub fn new(m: &CostMatch, qty: Option<f64>) -> Self {
        CostSuggestion { code: m.item.code.clone(), name: m.item.name.clone(), unit: m.item.unit.clone(), by: m.by.as_str().into(), qty }
    }
}

impl LayerRow {
    pub fn to_json(&self) -> serde_json::Value {
        json!({
            "i": self.layer_index, "material": self.material, "function": self.function,
            "function_source": self.function_source,
            "thickness_m": self.thickness_m, "area_net_m2": self.area_net_m2,
            "volume_m3": self.volume_m3, "mass_kg": self.mass_kg,
        })
    }
}

/// What a material text does in a build-up, from the library class its words name. The
/// estimate workbook prints this word; the ERP package gets [`guessed_word`].
pub fn layer_function(material: &str) -> Option<&'static str> {
    Some(match ddc_model::material_look::look_of(material)?.key {
        "concrete" | "masonry" | "brick" | "steel" | "timber" => "structure",
        "insulation" => "thermal",
        "plaster" | "render" => "finish",
        "glass" => "glazing",
        "roofing" => "covering",
        _ => return None,
    })
}

/// The exported word guessed from the material: which side a finish faces is not known.
fn guessed_word(material: &str) -> Option<&'static str> {
    match layer_function(material)? {
        "thermal" => Some("insulation"),
        "finish" | "glazing" => None,
        w => Some(w),
    }
}

/// The exported word of a stored role. A finish has none: which side it faces is not stored.
fn stored_word(role: LayerFn) -> Option<&'static str> {
    match role {
        LayerFn::Structure => Some("structure"),
        LayerFn::Insulation => Some("insulation"),
        LayerFn::Membrane => Some("membrane"),
        LayerFn::Substrate => Some("other"),
        LayerFn::Air | LayerFn::Finish1 | LayerFn::Finish2 => None,
    }
}

/// Chosen roles by (wall type, layer position), as the model tells them from guesses.
fn stored_roles(m: &Model) -> Result<HashMap<(i64, i64), LayerFn>, String> {
    if !has_table(m, "wall_layer_flag") {
        return Ok(HashMap::new());
    }
    let mut at: HashMap<i64, Vec<i64>> = HashMap::new();
    for r in run(m, "SELECT wtype, pos FROM wall_type_layer ORDER BY wtype, pos")? {
        if let (Some(t), Some(pos)) = (i(&r[0]), i(&r[1])) {
            at.entry(t).or_default().push(pos);
        }
    }
    let mut out = HashMap::new();
    for (t, pos) in at {
        let layers = m.wall_type_layers_full(t).map_err(|e| e.to_string())?;
        out.extend(pos.into_iter().zip(layers).filter(|(_, l)| !l.guessed).map(|(p, l)| ((t, p), l.function)));
    }
    Ok(out)
}

struct Cat {
    etype: &'static str,
    table: &'static str,
    sql: &'static str,
}

// id, level, type name, layer pos, material, thickness, qty area, qty volume, then for walls the type id
const CATS: &[Cat] = &[
    Cat {
        etype: "Wall",
        table: "wall",
        sql: "SELECT w.id, w.level, t.name, l.pos, l.material, l.thickness, NULL, q.volume, w.wtype \
              FROM wall w JOIN wall_type t ON t.id=w.wtype \
              JOIN wall_type_layer l ON l.wtype=w.wtype \
              LEFT JOIN wall_qty q ON q.wall=w.id AND q.pos=l.pos ORDER BY w.id, l.pos",
    },
    Cat {
        etype: "Slab",
        table: "slab",
        sql: "SELECT s.id, s.level, t.name, l.pos, l.material, l.thickness, q.area, q.volume \
              FROM slab s JOIN slab_type t ON t.id=s.stype JOIN slab_type_layer l ON l.stype=s.stype \
              LEFT JOIN slab_qty q ON q.slab=s.id AND q.pos=l.pos ORDER BY s.id, l.pos",
    },
    Cat {
        etype: "Roof",
        table: "roof",
        sql: "SELECT r.id, r.level, t.name, l.pos, l.material, l.thickness, q.area, q.volume \
              FROM roof r JOIN slab_type t ON t.id=r.stype JOIN slab_type_layer l ON l.stype=r.stype \
              LEFT JOIN roof_qty q ON q.roof=r.id AND q.pos=l.pos ORDER BY r.id, l.pos",
    },
    Cat {
        etype: "Ceiling",
        table: "ceiling",
        sql: "SELECT c.id, c.level, t.name, l.pos, l.material, l.thickness, q.area, q.volume \
              FROM ceiling c JOIN slab_type t ON t.id=c.stype JOIN slab_type_layer l ON l.stype=c.stype \
              LEFT JOIN ceiling_qty q ON q.ceiling=c.id AND q.pos=l.pos ORDER BY c.id, l.pos",
    },
];

fn is_air(material: &str) -> bool {
    let m = material.trim().to_lowercase();
    m == "air" || m.starts_with("air gap") || m.starts_with("air cavity")
}

/// Layer rows of all walls, slabs, roofs and ceilings, each with the (table, id) of its element.
/// Air gaps are skipped. Keys are minted for elements without one, as `collect` does.
pub fn collect_layers(m: &mut Model) -> Result<Vec<ElementLayer>, String> {
    for c in CATS {
        if has_table(m, c.table) {
            let ids: Vec<i64> = run(m, &format!("SELECT id FROM {} ORDER BY id", c.table))?.iter().filter_map(|r| i(&r[0])).collect();
            for id in ids {
                m.ensure_element_key(c.table, id).map_err(|e| e.to_string())?;
            }
        }
    }
    collect_layers_ro(m)
}

/// The same without writing to the model: an element without a key is named `table:id`.
pub fn collect_layers_ro(m: &Model) -> Result<Vec<ElementLayer>, String> {
    let levels: HashMap<i64, String> = m
        .level_list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(id, n, _)| (id, n))
        .collect();
    let roles = stored_roles(m)?;
    let mut density: HashMap<String, Option<f64>> = HashMap::new();
    let mut out = vec![];
    for c in CATS {
        let exists = m
            .sql()
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
                [c.table],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n > 0)
            .unwrap_or(false);
        if !exists {
            continue;
        }
        let rows = match run(m, c.sql) {
            Ok(r) => r,
            Err(e) if e.contains("no such table") || e.contains("no such column") => continue,
            Err(e) => return Err(format!("{} layers: {e}", c.table)),
        };
        let all_keys = m.element_keys().map_err(|e| e.to_string())?;
        let faces = match c.table {
            "wall" => m.wall_face_areas().map_err(|e| e.to_string())?,
            _ => HashMap::new(),
        };
        let mut cores: HashMap<i64, Vec<bool>> = HashMap::new();
        for v in rows {
            let id = i(&v[0]).ok_or("element id is not an integer")?;
            let material = s(&v[4]).unwrap_or_default();
            if is_air(&material) {
                continue;
            }
            let thickness = f(&v[5]).unwrap_or(0.0).max(0.0);
            let net = if c.table == "wall" {
                let wtype = i(&v[8]).unwrap_or(0);
                let flags = match cores.entry(wtype) {
                    Entry::Occupied(e) => e.into_mut(),
                    Entry::Vacant(e) => e.insert(m.wall_core_layers(wtype).map_err(|e| e.to_string())?),
                };
                let at = i(&v[3]).and_then(|p| usize::try_from(p).ok()).and_then(|p| flags.get(p));
                let core = at.copied().unwrap_or(false);
                faces.get(&id).map_or(0.0, |f| if core { f.core_net } else { f.net })
            } else {
                f(&v[6]).unwrap_or(0.0).max(0.0)
            };
            let volume = f(&v[7]).unwrap_or(net * thickness).max(0.0);
            let rho = *density.entry(material.clone()).or_insert_with(|| {
                m.material(&material)
                    .ok()
                    .and_then(|x| x.spec.density)
                    .filter(|d| d.is_finite() && *d > 0.0)
            });
            let key = all_keys.get(&(c.table.to_string(), id)).cloned().unwrap_or_else(|| format!("{}:{id}", c.table));
            let mass = rho.map(|d| volume * d);
            let cost = CostTable::builtin()
                .find(&[&material])
                .map(|mt| CostSuggestion::new(&mt, quantity_for_unit(&mt.item.unit, Some(net), Some(volume), None, None, mass)));
            let layer_index = i(&v[3]).unwrap_or(0);
            let stored = match c.table {
                "wall" => i(&v[8]).and_then(|t| roles.get(&(t, layer_index)).copied()),
                _ => None,
            };
            let (function, source) = match stored {
                Some(role) => (stored_word(role), "stored"),
                None => (guessed_word(&material), "guessed"),
            };
            out.push((
                (c.table.to_string(), id),
                LayerRow {
                    element_key: key,
                    element_type: c.etype.into(),
                    storey: i(&v[1]).and_then(|l| levels.get(&l).cloned()),
                    type_name: s(&v[2]).unwrap_or_default(),
                    layer_index,
                    function: function.map(String::from),
                    function_source: function.map(|_| source.to_string()),
                    material,
                    thickness_m: thickness,
                    area_net_m2: net,
                    volume_m3: volume,
                    mass_kg: mass,
                    cost,
                },
            ));
        }
    }
    Ok(out)
}

/// Layer rows as the `DDC_Layers` text of one element.
pub fn layers_json(rows: &[&LayerRow]) -> String {
    serde_json::Value::Array(rows.iter().map(|r| r.to_json()).collect()).to_string()
}
