// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a layered type says beyond its layers: fire and sound ratings as typed text, the surface
//! resistances typed by the user, the functions of floor and roof layers, and the thermal
//! transmittance calculated from the layers. All of it lives in property rows of the type.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{params, types::Value};

use crate::imported::PropWrite;
use crate::wall_types::{check_type, guess_type, LayerFn, TypeLayer};
use crate::{Error, LayerSpec, Model};

/// A type made of layers: walls, or the shared types of floors, roofs and ceilings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Layered {
    Wall,
    Slab,
}

impl Layered {
    pub fn table(self) -> &'static str {
        match self {
            Layered::Wall => "wall_type",
            Layered::Slab => "slab_type",
        }
    }

    fn pset(self) -> &'static str {
        match self {
            Layered::Wall => "Pset_WallCommon",
            Layered::Slab => "Pset_SlabCommon",
        }
    }
}

const FIRE: &str = "FireRating";
const SOUND: &str = "AcousticRating";
const RSI: &str = "Thermal.InsideSurfaceResistance";
const RSE: &str = "Thermal.OutsideSurfaceResistance";
const R_UNIT: &str = "m2K/W";
/// `[[material, function], ...]` of a floor type's layers, top first; an empty function is a guess.
pub(crate) const SLAB_FNS: &str = "Layers.Functions";

/// The typed values of a type; empty text and None mean "not entered".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeFacts {
    pub fire: String,
    pub sound: String,
    /// Surface resistances, m²·K/W.
    pub rsi: Option<f64>,
    pub rse: Option<f64>,
}

/// What a type gives its elements in schedules and IFC.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TypeRatings {
    pub fire: String,
    pub sound: String,
    /// W/(m²·K); only with every conductivity and both surface resistances.
    pub u: Option<f64>,
    /// Materials whose conductivity in `u` is the typical one of their class, in layer order.
    pub typical: Vec<String>,
}

/// Whether `k` is the class value this program puts into a new material of that name. Nothing
/// stored tells it from the same number typed by somebody, so it is one to check.
pub fn is_typical_conductivity(material: &str, k: f64) -> bool {
    crate::material_defaults(material).conductivity.is_some_and(|c| (c - k).abs() <= 1e-9 * c)
}

/// The materials of `layers` (material, conductivity) with a typical conductivity, each once.
pub fn typical_materials<'a>(layers: impl IntoIterator<Item = (&'a str, Option<f64>)>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for (m, k) in layers {
        if k.is_some_and(|k| is_typical_conductivity(m, k)) && !out.iter().any(|o| o == m) {
            out.push(m.to_string());
        }
    }
    out
}

/// Heat transfer through layers one behind the other.
#[derive(Clone, Debug, PartialEq)]
pub struct Transmittance {
    /// Indices of the layers without a conductivity.
    pub missing: Vec<usize>,
    /// Σ d/λ of the layers that have one, m²·K/W.
    pub resistance: f64,
    /// 1 / (rsi + Σ d/λ + rse), W/(m²·K); None while a layer lacks its conductivity.
    pub u: Option<f64>,
}

/// `layers` are (thickness m, conductivity W/(m·K)); a surface resistance not entered adds nothing.
pub fn transmittance(layers: &[(f64, Option<f64>)], rsi: Option<f64>, rse: Option<f64>) -> Transmittance {
    let mut missing = vec![];
    let mut resistance = 0.0;
    for (i, (d, k)) in layers.iter().enumerate() {
        match k.filter(|k| *k > 0.0 && k.is_finite()) {
            Some(k) => resistance += d / k,
            None => missing.push(i),
        }
    }
    let total = resistance + rsi.unwrap_or(0.0) + rse.unwrap_or(0.0);
    let u = (missing.is_empty() && total > 0.0 && total.is_finite()).then(|| 1.0 / total);
    Transmittance { missing, resistance, u }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::Text(t) => t.clone(),
        Value::Integer(i) => i.to_string(),
        Value::Real(x) => x.to_string(),
        _ => String::new(),
    }
}

fn number_of(v: &Value) -> Option<f64> {
    match v {
        Value::Real(x) => Some(*x),
        Value::Integer(i) => Some(*i as f64),
        _ => None,
    }
    .filter(|x| x.is_finite() && *x >= 0.0)
}

impl TypeFacts {
    fn read(&mut self, t: Layered, key: &str, v: &Value) {
        match key {
            RSI => self.rsi = number_of(v),
            RSE => self.rse = number_of(v),
            _ => match key.strip_prefix(t.pset()).and_then(|k| k.strip_prefix('.')) {
                Some(FIRE) => self.fire = text_of(v),
                Some(SOUND) => self.sound = text_of(v),
                _ => {}
            },
        }
    }
}

/// Use of a layered type, see [`Model::layered_type_use`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayeredUse {
    /// Level name and how many instances stand on it.
    pub levels: Vec<(String, u64)>,
    pub openings: u64,
}

impl Model {
    pub fn type_facts(&self, t: Layered, id: i64) -> Result<TypeFacts, Error> {
        let mut f = TypeFacts::default();
        for (key, v, _) in self.props(t.table(), id)? {
            f.read(t, &key, &v);
        }
        Ok(f)
    }

    /// Writes what differs from the stored values; nothing changed: no operation.
    pub fn set_type_facts(&mut self, t: Layered, id: i64, f: &TypeFacts) -> Result<(), Error> {
        if [f.rsi, f.rse].into_iter().flatten().any(|r| !(r.is_finite() && r >= 0.0)) {
            return Err(Error::Invalid("a surface resistance is a number of zero or more".into()));
        }
        let old = self.type_facts(t, id)?;
        let (fire, sound) = (format!("{}.{FIRE}", t.pset()), format!("{}.{SOUND}", t.pset()));
        let text = |s: &str| Some(s.trim()).filter(|s| !s.is_empty()).map(|s| (Value::Text(s.to_string()), ""));
        let num = |r: Option<f64>| r.map(|r| (Value::Real(r), R_UNIT));
        let mut sets = vec![];
        let mut put = |key, value| sets.push(PropWrite { kind: t.table(), id, key, value });
        if f.fire.trim() != old.fire.trim() {
            put(fire.as_str(), text(&f.fire));
        }
        if f.sound.trim() != old.sound.trim() {
            put(sound.as_str(), text(&f.sound));
        }
        if f.rsi != old.rsi {
            put(RSI, num(f.rsi));
        }
        if f.rse != old.rse {
            put(RSE, num(f.rse));
        }
        self.set_props(&sets)
    }

    /// Conductivities the project's materials have; a name without a row has none, whatever is
    /// typical of its class.
    pub fn known_conductivities(&self) -> Result<HashMap<String, f64>, Error> {
        let rows = self.material_rows()?.into_iter();
        Ok(rows
            .filter_map(|m| Some((m.spec.name, m.spec.conductivity.filter(|k| *k > 0.0)?)))
            .collect())
    }

    /// Ratings of the types that have any, by type id.
    pub fn type_ratings(&self, t: Layered) -> Result<BTreeMap<i64, TypeRatings>, Error> {
        let mut facts: BTreeMap<i64, TypeFacts> = BTreeMap::new();
        {
            let mut st = self.sql().prepare("SELECT ref, key, value FROM prop WHERE kind=?1")?;
            let mut rows = st.query([t.table()])?;
            while let Some(r) = rows.next()? {
                let key: String = r.get(1)?;
                facts.entry(r.get(0)?).or_default().read(t, &key, &r.get(2)?);
            }
        }
        facts.retain(|_, f| *f != TypeFacts::default());
        if facts.is_empty() {
            return Ok(BTreeMap::new());
        }
        let known = self.known_conductivities()?;
        let sql = match t {
            Layered::Wall => "SELECT material, thickness FROM wall_type_layer WHERE wtype=?1 ORDER BY pos",
            Layered::Slab => "SELECT material, thickness FROM slab_type_layer WHERE stype=?1 ORDER BY pos",
        };
        let mut st = self.sql().prepare(sql)?;
        let mut out = BTreeMap::new();
        for (id, f) in facts {
            let (mut u, mut typical) = (None, vec![]);
            if f.rsi.is_some() && f.rse.is_some() {
                let layers: Vec<(String, f64)> =
                    st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
                let of = |m: &String| known.get(m).copied();
                let sizes: Vec<(f64, Option<f64>)> = layers.iter().map(|(m, t)| (*t, of(m))).collect();
                u = Some(sizes).filter(|l| !l.is_empty()).and_then(|l| transmittance(&l, f.rsi, f.rse).u);
                if u.is_some() {
                    typical = typical_materials(layers.iter().map(|(m, _)| (m.as_str(), of(m))));
                }
            }
            let r = TypeRatings { fire: f.fire.trim().to_string(), sound: f.sound.trim().to_string(), u, typical };
            if r != TypeRatings::default() {
                out.insert(id, r);
            }
        }
        Ok(out)
    }

    /// Where the instances of a wall, floor, roof or ceiling type stand: their number on each
    /// level, lowest first, and the openings in its walls.
    pub fn layered_type_use(&self, t: crate::TypeRef) -> Result<LayeredUse, Error> {
        let mut levels: BTreeMap<i64, u64> = BTreeMap::new();
        for (table, col) in t.kind.instance_tables() {
            if !crate::mesh_edit::has_table(self.sql(), table)? {
                continue;
            }
            let mut st = self.sql().prepare(&format!("SELECT level, COUNT(*) FROM {table} WHERE {col}=?1 GROUP BY level"))?;
            let rows = st.query_map([t.id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
            for r in rows {
                let (l, n) = r?;
                *levels.entry(l).or_default() += n as u64;
            }
        }
        let mut st = self.sql().prepare("SELECT id, name FROM level ORDER BY elevation, id")?;
        let names: Vec<(i64, String)> =
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        let openings: i64 = match t.kind {
            crate::TypeKind::Wall => self.sql().query_row(
                "SELECT COUNT(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.wtype=?1",
                [t.id],
                |r| r.get(0),
            )?,
            _ => 0,
        };
        Ok(LayeredUse {
            levels: names.into_iter().filter_map(|(id, name)| Some((name, *levels.get(&id)?))).collect(),
            openings: openings as u64,
        })
    }

    /// Layers of a floor, roof or ceiling type, top first. The functions stored with it count
    /// while they name the same materials in the same order; else they are guesses.
    pub fn slab_type_layers_full(&self, id: i64) -> Result<Vec<TypeLayer>, Error> {
        let mut st = self
            .sql()
            .prepare("SELECT pos, material, thickness FROM slab_type_layer WHERE stype=?1 ORDER BY pos")?;
        let base: Vec<(i64, String, f64)> = st
            .query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let stored: Option<Vec<(String, String)>> = self
            .props(Layered::Slab.table(), id)?
            .into_iter()
            .find(|p| p.0 == SLAB_FNS)
            .and_then(|p| serde_json::from_str(&text_of(&p.1)).ok());
        let chosen: Vec<Option<LayerFn>> = stored
            .filter(|v| v.len() == base.len() && v.iter().zip(&base).all(|(a, b)| a.0 == b.1))
            .map_or_else(|| vec![None; base.len()], |v| v.iter().map(|x| LayerFn::parse(&x.1)).collect());
        let guess = guess_type(&base);
        Ok(base
            .into_iter()
            .zip(chosen.into_iter().zip(guess))
            .map(|((_, m, t), (f, g))| TypeLayer { guessed: f.is_none(), ..TypeLayer::new(&m, t, f.unwrap_or(g)) })
            .collect())
    }

    /// Name, layers and layer functions of a floor, roof or ceiling type.
    pub fn edit_slab_type(&mut self, id: i64, name: &str, layers: &[TypeLayer]) -> Result<(), Error> {
        check_type(name, layers)?;
        let old = self.slab_type_layers_full(id)?;
        let same = old.len() == layers.len()
            && old.iter().zip(layers).all(|(a, b)| a.material == b.material && a.thickness == b.thickness);
        let named = self.type_info(crate::TypeRef::new(crate::TypeKind::Slab, id))?;
        if !same || named.is_none_or(|i| i.name != name.trim()) {
            let specs: Vec<LayerSpec> = layers.iter().map(TypeLayer::spec).collect();
            self.set_slab_type(id, name, &specs)?;
        }
        // the names as stored: an empty one has been given a material
        let now = self.slab_type_layers_full(id)?;
        let stated = |l: &TypeLayer| Some(l.function).filter(|_| !l.guessed);
        if now.iter().map(stated).eq(layers.iter().map(stated)) {
            return Ok(());
        }
        let v = functions_text(now.iter().zip(layers).map(|(n, l)| (n.material.as_str(), stated(l))))?;
        self.set_prop(Layered::Slab.table(), id, SLAB_FNS, Some((Value::Text(v), "")))
    }
}

/// The stored functions `text` with material `from` called `to`; None: it does not name `from`.
pub(crate) fn functions_renamed(text: &str, from: &str, to: &str) -> Option<String> {
    let mut v: Vec<(String, String)> = serde_json::from_str(text).ok()?;
    let mut hit = false;
    for l in v.iter_mut().filter(|l| l.0 == from) {
        l.0 = to.to_string();
        hit = true;
    }
    if hit { serde_json::to_string(&v).ok() } else { None }
}

fn functions_text<'a>(layers: impl Iterator<Item = (&'a str, Option<LayerFn>)>) -> Result<String, Error> {
    let v: Vec<(&str, &str)> = layers.map(|(m, f)| (m, f.map_or("", LayerFn::key))).collect();
    serde_json::to_string(&v).map_err(|e| Error::Invalid(e.to_string()))
}

/// Stores the functions a file states for the layers of a new floor, roof or ceiling type, as
/// [`crate::put_layer_roles`] does for walls; none stated: nothing is written.
pub fn put_slab_layer_roles(
    db: &rusqlite::Connection,
    snaps: &mut crate::Snapshots,
    stype: i64,
    layers: &[(String, f64)],
    roles: &[Option<LayerFn>],
) -> Result<(), Error> {
    if roles.len() != layers.len() || roles.iter().all(Option::is_none) {
        return Ok(());
    }
    let v = functions_text(layers.iter().map(|l| l.0.as_str()).zip(roles.iter().copied()))?;
    snaps.watermark(db, "prop")?;
    snaps.save(db, "prop", "ref", stype)?;
    db.execute(
        "INSERT OR REPLACE INTO prop(kind,ref,key,value,unit) VALUES (?1,?2,?3,?4,'')",
        params![Layered::Slab.table(), stype, SLAB_FNS, v],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "type_facts_tests.rs"]
mod tests;
