// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Area plans by DIN 277: every room is an area bounded by its walls and separators (its outline
//! is edited by hand like any room), with a DIN 277 category in the project parameter
//! [`PARAM`]. The report totals the categories per storey: NUF 1-7, TF and VF make the NRF; the
//! BGF is measured to the outside of the outer walls (`area_std` footprint) and the KGF is what
//! the walls take, BGF less NRF. A level whose plan is an area plan ([`AREA_PLAN_KEY`]) draws
//! its rooms filled with the colour of their category, on screen and on sheets.

use ddc_ops::{Field, Op, Ref, Targets, Value as OpValue};

use crate::{Error, Model, PVal, ParamSpec, ParamType};

/// Project parameter of a room that holds its category key (`NUF1` ... `VF`).
pub const PARAM: &str = "DIN 277";
/// Property of a level (`prop`, kind `level`) whose plan is drawn as an area plan.
pub const AREA_PLAN_KEY: &str = "area_plan.area_plan";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Din277 {
    Nuf1,
    Nuf2,
    Nuf3,
    Nuf4,
    Nuf5,
    Nuf6,
    Nuf7,
    Tf,
    Vf,
}

impl Din277 {
    pub const ALL: [Din277; 9] = [
        Self::Nuf1,
        Self::Nuf2,
        Self::Nuf3,
        Self::Nuf4,
        Self::Nuf5,
        Self::Nuf6,
        Self::Nuf7,
        Self::Tf,
        Self::Vf,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Nuf1 => "NUF1",
            Self::Nuf2 => "NUF2",
            Self::Nuf3 => "NUF3",
            Self::Nuf4 => "NUF4",
            Self::Nuf5 => "NUF5",
            Self::Nuf6 => "NUF6",
            Self::Nuf7 => "NUF7",
            Self::Tf => "TF",
            Self::Vf => "VF",
        }
    }

    /// The key as written by hand or by a model: case, spaces, dashes and dots do not matter
    /// ("nuf 1", "NUF-1", "NF 1" for the older edition's NF).
    pub fn parse(s: &str) -> Option<Self> {
        let k: String = s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_uppercase();
        let k = match k.strip_prefix("NF").filter(|r| r.len() == 1) {
            Some(n) => format!("NUF{n}"),
            None => k,
        };
        Self::ALL.into_iter().find(|c| c.key() == k)
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }

    /// Usable area (Nutzungsfläche) group.
    pub fn is_nuf(self) -> bool {
        !matches!(self, Self::Tf | Self::Vf)
    }

    /// Catalog key of the category's name.
    pub fn label_key(self) -> String {
        format!("area_plan.cat.{}", self.key().to_lowercase())
    }

    /// Fill colour of the category on area plans: one hue per category, light enough for text.
    pub fn rgb(self) -> [u8; 3] {
        match self {
            Self::Nuf1 => [255, 228, 140],
            Self::Nuf2 => [170, 210, 240],
            Self::Nuf3 => [245, 180, 190],
            Self::Nuf4 => [215, 190, 150],
            Self::Nuf5 => [170, 225, 165],
            Self::Nuf6 => [215, 175, 225],
            Self::Nuf7 => [210, 210, 210],
            Self::Tf => [250, 170, 130],
            Self::Vf => [180, 200, 225],
        }
    }

    /// The category a room's use class suggests (`area_std` classes); None for spaces outside
    /// the walls, which DIN 277 does not count in the NRF.
    pub fn of_class(class: &str) -> Option<Self> {
        Some(match class {
            "living" => Self::Nuf1,
            "work" => Self::Nuf2,
            "circulation" => Self::Vf,
            "technical" => Self::Tf,
            "balcony" | "loggia" | "terrace" | "external" | crate::area_std::OPEN => return None,
            _ => Self::Nuf7,
        })
    }
}

/// Whether a field names the category parameter: the assistant writes it lower-cased
/// ("din 277"), a sheet may prefix it (`param.`); "DIN277" and "din_277" are the same.
pub fn is_field(name: &str) -> bool {
    let squash = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    squash(name.strip_prefix(crate::ops_apply::set::PARAM_PREFIX).unwrap_or(name)) == squash(PARAM)
}

/// The one spelling of a written category; blank clears it (None). Err names the valid keys.
pub fn canonical(text: &str) -> Result<Option<&'static str>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    Din277::parse(text).map(|c| Some(c.key())).ok_or_else(|| {
        let keys: Vec<&str> = Din277::ALL.iter().map(|c| c.key()).collect();
        format!("`{PARAM}`: \"{text}\" is not a DIN 277 category; one of {}", keys.join(", "))
    })
}

/// Whether the stored choice of a level's plan is DIN 277; a text names an own area scheme.
fn is_din(v: &rusqlite::types::Value) -> bool {
    use rusqlite::types::Value;
    !matches!(v, Value::Null | Value::Integer(0) | Value::Text(_))
}

/// Whether `level` is drawn as an area plan, read inside an operation.
pub(crate) fn area_plan_in(db: &rusqlite::Connection, level: i64) -> Result<bool, Error> {
    use rusqlite::{types::Value, OptionalExtension};
    let v: Option<Value> = db
        .query_row(
            "SELECT value FROM prop WHERE kind='level' AND ref=?1 AND key=?2",
            rusqlite::params![level, AREA_PLAN_KEY],
            |r| r.get(0),
        )
        .optional()?;
    Ok(v.is_some_and(|v| is_din(&v)))
}

/// After an area boundary: each part that held no room but lay in a room's region before (`before`)
/// becomes an area with that room's name, height and category. Returns the inverse.
pub(crate) fn split_areas(
    db: &rusqlite::Connection,
    level: i64,
    before: &[ddc_geom::rooms::Region],
) -> Result<crate::ops::Inv, Error> {
    use ddc_geom::v2;
    use rusqlite::{params, types::Value};
    let rooms: Vec<(i64, ddc_geom::V2)> = {
        let mut st = db.prepare("SELECT id, px, py FROM room WHERE level=?1 ORDER BY id")?;
        let it = st.query_map([level], |r| Ok((r.get(0)?, v2(r.get(1)?, r.get(2)?))))?;
        it.collect::<Result<_, _>>()?
    };
    let mut inv = crate::ops::Inv::default();
    for part in crate::rooms::arrangement(db, level)?.rooms {
        if rooms.iter().any(|(_, p)| part.contains(*p)) {
            continue;
        }
        let rings: Vec<&[ddc_geom::V2]> =
            std::iter::once(part.outer.as_slice()).chain(part.holes.iter().map(|h| h.as_slice())).collect();
        let Some(p) = ddc_geom::rooms::interior_point(&rings) else { continue };
        let Some(old) = before.iter().find(|b| b.contains(p)) else { continue };
        let Some(&(src, _)) = rooms.iter().find(|(_, q)| old.contains(*q)) else { continue };
        db.execute(
            "INSERT INTO room(level,name,number,px,py,height) SELECT level,name,number,?2,?3,height FROM room WHERE id=?1",
            params![src, p.x, p.y],
        )?;
        let id = db.last_insert_rowid();
        crate::rooms::renumber_copy(db, id)?;
        db.execute(
            "INSERT INTO pparam_val(param,kind,ref,value) SELECT param,kind,?2,value FROM pparam_val WHERE kind='room' AND ref=?1",
            params![src, id],
        )?;
        inv = inv.then(
            crate::ops::Inv::default()
                .sql("DELETE FROM pparam_val WHERE kind='room' AND ref=?1", vec![Value::Integer(id)])
                .delete("room", "id", id),
        );
    }
    Ok(inv)
}

/// The parameter definition written the first time a category is set.
pub fn param_spec() -> ParamSpec {
    ParamSpec {
        name: PARAM.to_string(),
        ptype: ParamType::Text,
        per_type: false,
        unit: String::new(),
        group: "din277".to_string(),
        guid: None,
        categories: vec!["room".to_string()],
    }
}

/// The edit that gives `rooms` the category `cat` (None clears it): the one op the hand, the
/// assistant and scripts send, applied as one undo step.
pub fn set_op(rooms: &[i64], cat: Option<Din277>) -> Op {
    let value = match cat {
        Some(c) => OpValue::text(c.key()),
        None => OpValue { v: serde_json::Value::Null, unit: None },
    };
    Op::Set {
        target: Targets::Refs { refs: rooms.iter().map(|&r| Ref::id(ddc_ops::Cat::Room, r)).collect() },
        fields: vec![Field::new(PARAM, value)],
    }
}

/// One room of an area plan.
#[derive(Clone, Debug, PartialEq)]
pub struct AreaRoom {
    pub room: i64,
    pub level: i64,
    pub number: String,
    pub name: String,
    /// The stored category, else the one its name suggests (`guessed`); None: not counted.
    pub cat: Option<Din277>,
    pub guessed: bool,
    pub area: f64,
    /// [outer, holes...] in plan metres.
    pub rings: Vec<Vec<(f64, f64)>>,
}

/// One storey's totals, m2.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AreaLevel {
    pub level: i64,
    pub name: String,
    /// By [`Din277::ALL`].
    pub by_cat: [f64; 9],
    pub rooms: usize,
    /// Rooms counted by a guessed category.
    pub guessed: usize,
    /// Rooms with no category (spaces outside the walls).
    pub uncounted: usize,
    /// Gross floor area, to the outside of the outer walls; None: no closed outline.
    pub bgf: Option<f64>,
    /// NRF of the storeys in a total that have no closed outline, so no BGF.
    pub no_outline: f64,
}

impl AreaLevel {
    pub fn nuf(&self) -> f64 {
        Din277::ALL.iter().filter(|c| c.is_nuf()).map(|c| self.by_cat[c.index()]).sum()
    }
    pub fn tf(&self) -> f64 {
        self.by_cat[Din277::Tf.index()]
    }
    pub fn vf(&self) -> f64 {
        self.by_cat[Din277::Vf.index()]
    }
    /// Net room area: NUF + TF + VF.
    pub fn nrf(&self) -> f64 {
        self.by_cat.iter().sum()
    }
    /// Construction area: BGF less NRF, never below zero.
    pub fn kgf(&self) -> Option<f64> {
        self.bgf.map(|b| (b - (self.nrf() - self.no_outline)).max(0.0))
    }
    fn add(&mut self, o: &AreaLevel) {
        for (a, b) in self.by_cat.iter_mut().zip(o.by_cat) {
            *a += b;
        }
        self.rooms += o.rooms;
        self.no_outline += if o.bgf.is_none() { o.nrf() } else { o.no_outline };
        self.guessed += o.guessed;
        self.uncounted += o.uncounted;
        self.bgf = match (self.bgf, o.bgf) {
            (Some(a), Some(b)) => Some(a + b),
            (a, b) => a.or(b),
        };
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct AreaPlanReport {
    pub levels: Vec<AreaLevel>,
    pub rooms: Vec<AreaRoom>,
    /// The building: the storeys summed (`level` 0, empty name).
    pub total: AreaLevel,
}

impl Model {
    /// The stored DIN 277 category of a room.
    pub fn area_category(&self, room: i64) -> Result<Option<Din277>, Error> {
        let Some(d) = self.param_by_name(PARAM)? else {
            return Ok(None);
        };
        Ok(match self.param_value_of(&d, "room", room)? {
            Some(PVal::Text(t)) => Din277::parse(&t),
            _ => None,
        })
    }

    /// Whether the plan of `level` is drawn as an area plan.
    pub fn is_area_plan(&self, level: i64) -> Result<bool, Error> {
        Ok(self
            .props("level", level)?
            .iter()
            .any(|(k, v, _)| k == AREA_PLAN_KEY && is_din(v)))
    }

    /// Turns the area plan of `level` on or off; one undo step.
    pub fn set_area_plan(&mut self, level: i64, on: bool) -> Result<(), Error> {
        let v = on.then(|| (rusqlite::types::Value::Integer(1), ""));
        self.set_prop("level", level, AREA_PLAN_KEY, v)
    }

    /// The rooms of `level` (all levels for None) with their categories and outlines.
    pub fn area_rooms(&self, level: Option<i64>) -> Result<Vec<AreaRoom>, Error> {
        let def = self.param_by_name(PARAM)?;
        let rows: Vec<(i64, i64, String, String, f64, Option<String>)> = {
            let mut st = self.db.prepare(
                "SELECT r.id, r.level, r.number, r.name, q.area, q.rings FROM room r \
                 JOIN room_qty q ON q.room=r.id WHERE ?1 IS NULL OR r.level=?1 ORDER BY r.level, r.id",
            )?;
            let it = st.query_map([level], |x| Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get(3)?, x.get(4)?, x.get(5)?)))?;
            it.collect::<Result<_, _>>()?
        };
        let mut out = Vec::with_capacity(rows.len());
        for (room, lvl, number, name, area, rings) in rows {
            let stored = match &def {
                Some(d) => match self.param_value_of(d, "room", room)? {
                    Some(PVal::Text(t)) => Din277::parse(&t),
                    _ => None,
                },
                None => None,
            };
            let (cat, guessed) = match stored {
                Some(c) => (Some(c), false),
                None => {
                    let g = Din277::of_class(&crate::area_std::class_by_words(&name));
                    (g, g.is_some())
                }
            };
            out.push(AreaRoom { room, level: lvl, number, name, cat, guessed, area, rings: parse_rings(rings.as_deref()) });
        }
        Ok(out)
    }

    /// DIN 277 totals of every storey with rooms or a closed outline, and of the building.
    pub fn area_plan_report(&self) -> Result<AreaPlanReport, Error> {
        let off = self.not_counted()?;
        let mut rooms = self.area_rooms(None)?;
        rooms.retain(|r| !crate::left_out(&off, "room", r.room));
        let mut open = vec![];
        for (level, _, _) in self.level_list()? {
            open.extend(crate::area_std::open_rooms(self, level)?.into_iter().map(|o| o.0));
        }
        rooms.retain(|r| !open.contains(&r.room));
        let mut rep = AreaPlanReport::default();
        for (level, name, elevation) in self.level_list()? {
            let mine: Vec<&AreaRoom> = rooms.iter().filter(|r| r.level == level).collect();
            let fp = crate::area_std::footprint(self, level, elevation)?;
            if mine.is_empty() && fp.is_none() {
                continue;
            }
            let mut l = AreaLevel { level, name, bgf: fp.map(|f| f.0), ..AreaLevel::default() };
            for r in mine {
                l.rooms += 1;
                match r.cat {
                    Some(c) => {
                        l.by_cat[c.index()] += r.area;
                        l.guessed += usize::from(r.guessed);
                    }
                    None => l.uncounted += 1,
                }
            }
            rep.total.add(&l);
            rep.levels.push(l);
        }
        rep.rooms = rooms;
        Ok(rep)
    }
}

/// `room_qty.rings`: JSON [[[x, y], ...], ...]; an unreadable value gives no rings.
pub(crate) fn parse_rings(s: Option<&str>) -> Vec<Vec<(f64, f64)>> {
    let Some(v) = s.and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()) else {
        return vec![];
    };
    let pt = |p: &serde_json::Value| -> Option<(f64, f64)> {
        let a = p.as_array()?;
        Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
    };
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r.as_array().map(|r| r.iter().filter_map(pt).collect::<Vec<_>>()))
        .filter(|r| r.len() >= 3)
        .collect()
}

#[cfg(test)]
#[path = "din277_tests.rs"]
mod tests;
