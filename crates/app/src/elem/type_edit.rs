// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! One type edit for the type dialog, the element matrix and the AI tool `edit_type`: copy,
//! rename, layers (material, thickness, function, wrap), wrapping at inserts and ends, type
//! parameters and MEP route sizes. [`check`] refuses in words that name what is allowed;
//! [`edit`] writes everything one request asks as one undo step.

use ddc_geom::wall_edit::Wrap;
use ddc_model::{Align, Error, LayerFn, LayerSpec, MepResize, Model, PropWrite, TypeKind, TypeLayer, TypeRef};
use rusqlite::types::Value;

/// Longest type, material or parameter name, in characters.
pub const MAX_NAME: usize = 128;
pub const MAX_LAYERS: usize = ddc_model::wall_types::MAX_TYPE_LAYERS;
/// Thinnest and thickest layer, millimetres (the model's limits in metres).
pub const MIN_LAYER_MM: f64 = ddc_model::wall_types::MIN_LAYER_T * 1000.0;
pub const MAX_LAYER_MM: f64 = ddc_model::wall_types::MAX_LAYER_T * 1000.0;
pub const MAX_PARAMS: usize = 50;
pub const MAX_SIZES: usize = 50;
/// Wrap keys at inserts and at ends, as the wall structure stores them.
pub const WRAPS: [&str; 4] = ["none", "ext", "int", "both"];
/// Reference prefixes of the targets, as `type` takes them.
pub const PREFIXES: [&str; 13] = [
    "wall_type",
    "slab_type",
    "member_type",
    "stair_type",
    "railing_type",
    "curtain_type",
    "mep_system",
    "ramp_type",
    "footing_type",
    "strip_footing_type",
    "raft_type",
    "truss_type",
    "beam_system_type",
];

/// What a type edit changes: a type, or the route sizes of an MEP system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Type(TypeRef),
    Mep(i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayerIn {
    pub material: String,
    pub thickness_mm: f64,
    /// A `LayerFn` key; `None` guesses it from the material (walls only).
    pub function: Option<String>,
    /// The layer wraps at inserts and ends (walls only); `None` keeps it.
    pub wrap: Option<bool>,
}

/// Every route of a system with section `from` gets section `to` (millimetres; round: w only).
#[derive(Clone, Debug, PartialEq)]
pub struct SizeIn {
    pub domain: String,
    pub shape: String,
    pub from_mm: (f64, f64),
    pub to_mm: (f64, f64),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeEdit {
    /// Edit a copy under this name; the instances keep the original.
    pub duplicate_as: Option<String>,
    pub name: Option<String>,
    /// The whole layer list, exterior (or top) first.
    pub layers: Option<Vec<LayerIn>>,
    pub wrap_inserts: Option<String>,
    pub wrap_ends: Option<String>,
    /// Type parameters (name, value); an empty value removes one.
    pub params: Vec<(String, String)>,
    pub sizes: Vec<SizeIn>,
    /// Pinned instances may change with their type.
    pub allow_pinned: bool,
}

/// What [`edit`] did: the type written (the copy when one was made) and the instances it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Done {
    pub target: Target,
    pub created: bool,
    pub instances: usize,
    pub total_mm: Option<f64>,
}

/// A request with every value checked and in model units.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    target: Target,
    dup: Option<String>,
    name: Option<String>,
    layers: Option<Vec<TypeLayer>>,
    wraps: Option<Vec<Option<bool>>>,
    at_inserts: Option<Wrap>,
    at_ends: Option<Wrap>,
    params: Vec<(String, Option<Value>)>,
    sizes: Vec<MepResize>,
}

fn e(x: Error) -> String {
    x.to_string()
}

/// `wall_type:3`, `slab_type:2`, `member_type:5`, `stair_type:4`, `railing_type:1`,
/// `curtain_type:7` or `mep_system:2`.
pub fn parse_target(s: &str) -> Result<Target, String> {
    let allowed = || format!("type must be one of {}, then ':' and the id, such as wall_type:3", PREFIXES.join(", "));
    let (word, n) = s.trim().split_once(':').ok_or_else(allowed)?;
    let id: i64 = n.trim().parse().map_err(|_| format!("type id must be a whole number, got '{}'", n.trim()))?;
    let kind = match word.trim() {
        "wall_type" => TypeKind::Wall,
        "slab_type" => TypeKind::Slab,
        "member_type" => TypeKind::Member,
        "stair_type" => TypeKind::Stair,
        "railing_type" => TypeKind::Railing,
        "curtain_type" => TypeKind::Curtain,
        "ramp_type" => TypeKind::Ramp,
        "footing_type" => TypeKind::IsoFooting,
        "strip_footing_type" => TypeKind::StripFooting,
        "raft_type" => TypeKind::Raft,
        "truss_type" => TypeKind::Truss,
        "beam_system_type" => TypeKind::BeamSystem,
        "mep_system" => return Ok(Target::Mep(id)),
        _ => return Err(allowed()),
    };
    Ok(Target::Type(TypeRef::new(kind, id)))
}

/// The reference [`parse_target`] reads back.
pub fn target_text(t: Target) -> String {
    match t {
        Target::Mep(id) => format!("mep_system:{id}"),
        Target::Type(r) => {
            let p = match r.kind {
                TypeKind::Wall => "wall_type",
                TypeKind::Slab => "slab_type",
                TypeKind::Member => "member_type",
                TypeKind::Stair => "stair_type",
                TypeKind::Railing => "railing_type",
                TypeKind::Curtain => "curtain_type",
                TypeKind::Ramp => "ramp_type",
                TypeKind::IsoFooting => "footing_type",
                TypeKind::StripFooting => "strip_footing_type",
                TypeKind::Raft => "raft_type",
                TypeKind::Truss => "truss_type",
                TypeKind::BeamSystem => "beam_system_type",
                TypeKind::Comp => "comp_type",
            };
            format!("{p}:{}", r.id)
        }
    }
}

/// A trimmed name of 1..=[`MAX_NAME`] characters without control characters; any script and
/// direction (Arabic, Hebrew, Japanese) is kept as typed.
pub fn check_name(field: &str, s: &str) -> Result<String, String> {
    let t = s.trim();
    if t.is_empty() {
        return Err(format!("{field} is empty; give 1 to {MAX_NAME} characters"));
    }
    let n = t.chars().count();
    if n > MAX_NAME {
        return Err(format!("{field} has {n} characters; at most {MAX_NAME}"));
    }
    if t.chars().any(char::is_control) {
        return Err(format!("{field} has a line break, tab or other control character; give one line of text"));
    }
    Ok(t.to_string())
}

fn wrap_of(field: &str, s: &str) -> Result<Wrap, String> {
    Ok(match s.trim() {
        "none" => Wrap::None,
        "ext" => Wrap::Exterior,
        "int" => Wrap::Interior,
        "both" => Wrap::Both,
        other => return Err(format!("{field} is '{other}'; allowed: {}", WRAPS.join(", "))),
    })
}

fn function_keys() -> String {
    LayerFn::ALL.iter().map(|f| f.key()).collect::<Vec<_>>().join(", ")
}

fn layers_of(kind: TypeKind, ls: &[LayerIn]) -> Result<Vec<TypeLayer>, String> {
    if !matches!(kind, TypeKind::Wall | TypeKind::Slab) {
        return Err(format!(
            "layers: a {} type has no layers; layered types are wall_type and slab_type (floor, roof, ceiling)",
            kind.name()
        ));
    }
    if ls.is_empty() || ls.len() > MAX_LAYERS {
        return Err(format!("layers: {} given; give 1 to {MAX_LAYERS} layers, exterior or top first", ls.len()));
    }
    let mut out = Vec::with_capacity(ls.len());
    for (i, l) in ls.iter().enumerate() {
        let n = i + 1;
        let mat = check_name(&format!("layers[{n}].material"), &l.material)?;
        let t = l.thickness_mm;
        if !(t.is_finite() && (MIN_LAYER_MM..=MAX_LAYER_MM).contains(&t)) {
            return Err(format!(
                "layers[{n}].thickness_mm is {t}; allowed {MIN_LAYER_MM} to {MAX_LAYER_MM} mm (a layer of 0 mm is refused)"
            ));
        }
        let given = l.function.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if kind != TypeKind::Wall && (given.is_some() || l.wrap.is_some()) {
            return Err(format!("layers[{n}]: function and wrap are stored for wall layers only"));
        }
        let f = match given {
            None => LayerFn::guess(&mat),
            Some(s) => LayerFn::parse(s)
                .ok_or_else(|| format!("layers[{n}].function is '{s}'; allowed: {}", function_keys()))?,
        };
        let mut layer = TypeLayer::new(&mat, t / 1000.0, f);
        layer.guessed = given.is_none();
        out.push(layer);
    }
    let total: f64 = out.iter().map(|l| l.thickness).sum();
    if !total.is_finite() || total <= 0.0 {
        return Err("layers: total thickness is 0 mm; give at least one layer above 0".into());
    }
    Ok(out)
}

fn value_of(s: &str) -> Option<Value> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    Some(match ddc_ui::numparse::parse(s, crate::units::ui_decimal_mark()) {
        Ok(x) => Value::Real(x),
        Err(_) => Value::Text(s.to_string()),
    })
}

/// Sizes of the routes of `sys`: (domain, shape, w, h), metres.
fn route_sizes(m: &Model, sys: i64) -> Result<Vec<(String, String, f64, f64)>, String> {
    let mut st = m
        .sql()
        .prepare("SELECT DISTINCT domain, shape, w, h FROM mep_run WHERE system=?1 ORDER BY domain, shape, w, h")
        .map_err(|x| x.to_string())?;
    let v = st
        .query_map([sys], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|x| x.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|x| x.to_string())?;
    Ok(v)
}

fn size_words(v: &[(String, String, f64, f64)]) -> String {
    let w: Vec<String> = v
        .iter()
        .map(|(d, s, w, h)| format!("{d} {s} {:.0}x{:.0}", w * 1000.0, h * 1000.0))
        .collect();
    if w.is_empty() {
        "none (the system has no routes)".into()
    } else {
        w.join(", ")
    }
}

/// Instances `edit` would change in place (none when a copy is edited).
pub fn affected(m: &Model, t: Target, ed: &TypeEdit) -> Result<Vec<(&'static str, i64)>, String> {
    match t {
        Target::Type(r) if ed.duplicate_as.is_none() => m.instances_of(r).map_err(e),
        _ => Ok(vec![]),
    }
}

/// Every value of `ed` checked against the model; nothing is written.
pub fn check(m: &Model, target: Target, ed: &TypeEdit) -> Result<Checked, String> {
    let mut c = Checked {
        target,
        dup: None,
        name: None,
        layers: None,
        wraps: None,
        at_inserts: None,
        at_ends: None,
        params: vec![],
        sizes: vec![],
    };
    let r = match target {
        Target::Mep(sys) => {
            let any = ed.duplicate_as.is_some()
                || ed.name.is_some()
                || ed.layers.is_some()
                || ed.wrap_inserts.is_some()
                || ed.wrap_ends.is_some()
                || !ed.params.is_empty();
            if any {
                return Err("an MEP system takes sizes only; duplicate_as, name, layers, wrap and params are for types".into());
            }
            let known: i64 = m
                .sql()
                .query_row("SELECT count(*) FROM mep_system WHERE id=?1", [sys], |r| r.get(0))
                .unwrap_or(0);
            if known == 0 {
                return Err(format!("no mep_system:{sys}; list_types or get_context list the systems"));
            }
            if ed.sizes.is_empty() || ed.sizes.len() > MAX_SIZES {
                return Err(format!("sizes: {} given; give 1 to {MAX_SIZES}", ed.sizes.len()));
            }
            let have = route_sizes(m, sys)?;
            for (i, s) in ed.sizes.iter().enumerate() {
                let n = i + 1;
                let round = s.shape.trim() == "round";
                let ok = |x: f64| x.is_finite() && x > 0.0 && x <= 5000.0;
                if !(ok(s.to_mm.0) && (round || ok(s.to_mm.1))) {
                    return Err(format!("sizes[{n}].to is {}x{}; allowed above 0 to 5000 mm", s.to_mm.0, s.to_mm.1));
                }
                let (w, h) = (s.from_mm.0 / 1000.0, s.from_mm.1 / 1000.0);
                let hit = have.iter().find(|g| {
                    g.0 == s.domain.trim() && g.1 == s.shape.trim() && (g.2 - w).abs() < 1e-6 && (round || (g.3 - h).abs() < 1e-6)
                });
                let Some(g) = hit else {
                    return Err(format!("sizes[{n}]: no route of {} {} {}x{}; the system has: {}", s.domain, s.shape, s.from_mm.0, s.from_mm.1, size_words(&have)));
                };
                let nw = s.to_mm.0 / 1000.0;
                let nh = if round { nw } else { s.to_mm.1 / 1000.0 };
                c.sizes.push(MepResize { domain: g.0.clone(), shape: g.1.clone(), w: g.2, h: g.3, nw, nh });
            }
            return Ok(c);
        }
        Target::Type(r) => r,
    };
    if r.kind == TypeKind::Comp {
        return Err("a component type is edited in the family editor, not here".into());
    }
    if !ed.sizes.is_empty() {
        return Err("sizes are for an MEP system (type mep_system:N)".into());
    }
    if m.type_info(r).map_err(e)?.is_none() {
        return Err(format!("no {}; list_types lists the types", target_text(target)));
    }
    c.dup = ed.duplicate_as.as_deref().map(|s| check_name("duplicate_as", s)).transpose()?;
    c.name = ed.name.as_deref().map(|s| check_name("name", s)).transpose()?;
    if let Some(ls) = &ed.layers {
        c.layers = Some(layers_of(r.kind, ls)?);
        if ls.iter().any(|l| l.wrap.is_some()) {
            c.wraps = Some(ls.iter().map(|l| l.wrap).collect());
        }
    }
    if ed.wrap_inserts.is_some() || ed.wrap_ends.is_some() {
        if r.kind != TypeKind::Wall {
            return Err("wrap_inserts and wrap_ends are for wall types only".into());
        }
        c.at_inserts = ed.wrap_inserts.as_deref().map(|s| wrap_of("wrap_inserts", s)).transpose()?;
        c.at_ends = ed.wrap_ends.as_deref().map(|s| wrap_of("wrap_ends", s)).transpose()?;
    }
    if ed.params.len() > MAX_PARAMS {
        return Err(format!("params: {} given; at most {MAX_PARAMS}", ed.params.len()));
    }
    for (i, (k, v)) in ed.params.iter().enumerate() {
        let k = check_name(&format!("params[{}].name", i + 1), k)?;
        if v.chars().count() > 1000 {
            return Err(format!("params[{}].value is longer than 1000 characters", i + 1));
        }
        c.params.push((k, value_of(v)));
    }
    let any = c.dup.is_some()
        || c.name.is_some()
        || c.layers.is_some()
        || c.at_inserts.is_some()
        || c.at_ends.is_some()
        || !c.params.is_empty();
    if !any {
        return Err("nothing to change: give duplicate_as, name, layers, wrap_inserts, wrap_ends or params".into());
    }
    let shapes = c.layers.is_some() || c.wraps.is_some() || c.at_inserts.is_some() || c.at_ends.is_some();
    if shapes && !ed.allow_pinned {
        let pinned: Vec<String> = affected(m, target, ed)?
            .into_iter()
            .filter(|(t, id)| m.is_pinned(t, *id).unwrap_or(false))
            .map(|(t, id)| format!("{t}:{id}"))
            .collect();
        if !pinned.is_empty() {
            let shown: Vec<&str> = pinned.iter().take(5).map(String::as_str).collect();
            return Err(format!(
                "{} pinned instance(s) of this type would change ({}); unpin them, set allow_pinned true, or set duplicate_as to edit a copy",
                pinned.len(),
                shown.join(", ")
            ));
        }
    }
    Ok(c)
}

/// Writes a checked edit with no undo step of its own: the caller's operation holds it
/// ([`edit`], `Editor::run_op`, an AI plan step).
pub fn apply(m: &mut Model, c: &Checked) -> Result<Done, Error> {
    let r = match c.target {
        Target::Mep(sys) => {
            let n = m.set_mep_sizes(sys, &c.sizes)?;
            return Ok(Done { target: c.target, created: false, instances: n, total_mm: None });
        }
        Target::Type(r) => r,
    };
    let (t, created) = match &c.dup {
        Some(n) => (m.duplicate_type_ref(r, n)?, true),
        None => (r, false),
    };
    if let Some(n) = &c.name {
        m.rename_type(t, n)?;
    }
    let mut total = None;
    if let Some(ls) = &c.layers {
        let name = m.type_info(t)?.map(|i| i.name).ok_or_else(|| Error::Invalid("the type is gone".into()))?;
        match t.kind {
            TypeKind::Wall => {
                m.edit_wall_type(t.id, &name, ls, Align::Core)?;
            }
            _ => {
                let specs: Vec<LayerSpec> = ls.iter().map(TypeLayer::spec).collect();
                m.set_slab_type(t.id, &name, &specs)?;
            }
        }
        total = Some(ls.iter().map(|l| l.thickness).sum::<f64>() * 1000.0);
    }
    if c.wraps.is_some() || c.at_inserts.is_some() || c.at_ends.is_some() {
        // the stored structure is read at its own top so writing it back moves no region
        let top: f64 = m
            .sql()
            .query_row("SELECT max(z1) FROM wall_region WHERE wtype=?1", [t.id], |r| r.get::<_, Option<f64>>(0))
            .ok()
            .flatten()
            .filter(|h| *h > 0.0)
            .unwrap_or(3.0);
        let mut s = m.wall_structure(t.id, top)?;
        if let Some(w) = c.at_inserts {
            s.at_inserts = w;
        }
        if let Some(w) = c.at_ends {
            s.at_ends = w;
        }
        if let Some(ws) = &c.wraps {
            for (i, w) in ws.iter().enumerate() {
                if let (Some(w), Some(slot)) = (w, s.wraps.get_mut(i)) {
                    *slot = *w;
                }
            }
        }
        m.set_wall_structure(t.id, &s)?;
    }
    if !c.params.is_empty() {
        let table = t.kind.table();
        let sets: Vec<PropWrite<'_>> = c
            .params
            .iter()
            .map(|(k, v)| PropWrite { kind: table, id: t.id, key: k, value: v.clone().map(|v| (v, "")) })
            .collect();
        m.set_props(&sets)?;
    }
    let instances = m.type_use_count(t)?;
    Ok(Done { target: Target::Type(t), created, instances, total_mm: total })
}

/// [`check`] then [`apply`] as one undo step.
pub fn edit(m: &mut Model, target: Target, ed: &TypeEdit) -> Result<Done, String> {
    let c = check(m, target, ed)?;
    m.step(|m| apply(m, &c)).map(|(d, _)| d).map_err(e)
}

/// Layers of a layered type as [`LayerIn`] (millimetres), exterior or top first: the start of
/// an edit that changes one value.
pub fn layers(m: &Model, t: TypeRef) -> Result<Vec<LayerIn>, String> {
    match t.kind {
        TypeKind::Wall => Ok(m
            .wall_type_layers_full(t.id)
            .map_err(e)?
            .into_iter()
            .map(|l| LayerIn {
                material: l.material,
                thickness_mm: l.thickness * 1000.0,
                function: (!l.guessed).then(|| l.function.key().to_string()),
                wrap: None,
            })
            .collect()),
        TypeKind::Slab => {
            let mut st = m
                .sql()
                .prepare("SELECT material, thickness FROM slab_type_layer WHERE stype=?1 ORDER BY pos")
                .map_err(|x| x.to_string())?;
            let v = st
                .query_map([t.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)))
                .map_err(|x| x.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|x| x.to_string())?;
            Ok(v.into_iter()
                .map(|(material, t)| LayerIn { material, thickness_mm: t * 1000.0, function: None, wrap: None })
                .collect())
        }
        k => Err(format!("a {} type has no layers", k.name())),
    }
}

#[cfg(test)]
#[path = "type_edit_tests.rs"]
mod tests;
