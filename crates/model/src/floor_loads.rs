// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stored gravity loads as calculations read them: characteristic values, SI, downwards positive.

use std::collections::HashMap;

use rusqlite::types::Value;
use rusqlite::Connection;
use serde_json::Value as J;

use crate::ops::Inv;
use crate::{Error, Model};

/// Load target prefixes and the table of the element they name.
const HOSTS: [(&str, &str); 5] =
    [("p:slab:", "slab"), ("p:wall:", "wall"), ("m:beam:", "beam"), ("m:column:", "col"), ("m:brace:", "brace")];

/// Tables whose deletion can leave a load without its element.
pub(crate) const HOST_TABLES: [&str; 5] = ["slab", "wall", "beam", "col", "brace"];

fn host(key: &str) -> Option<(&'static str, &'static str, i64)> {
    let key = key.split_once('@').map_or(key, |k| k.0);
    HOSTS.iter().find_map(|(p, t)| Some((*p, *t, key.strip_prefix(p)?.parse().ok()?)))
}

fn keys(target: &str) -> Vec<String> {
    match serde_json::from_str::<J>(target) {
        Ok(J::Array(a)) => a.iter().filter_map(J::as_str).map(str::to_string).collect(),
        _ => vec![target.to_string()],
    }
}

fn targets(db: &Connection) -> Result<Vec<(i64, String)>, Error> {
    let mut st = db.prepare("SELECT id, target FROM load ORDER BY id")?;
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Loads go with their element, in the same undo step: a load left with no target is deleted.
pub(crate) fn prune(db: &Connection) -> Result<Inv, Error> {
    let mut inv = Inv::default();
    for (id, target) in targets(db)? {
        let all = keys(&target);
        let mut alive = vec![];
        for k in &all {
            let gone = match host(k) {
                Some((_, table, n)) => {
                    let sql = format!("SELECT count(*) FROM {table} WHERE id=?1");
                    db.query_row(&sql, [n], |r| r.get::<_, i64>(0))? == 0
                }
                None => false,
            };
            if !gone {
                alive.push(k.clone());
            }
        }
        if alive.len() == all.len() {
            continue;
        }
        if alive.is_empty() {
            inv = inv.restore(db, "load", "id", id)?;
            db.execute("DELETE FROM load WHERE id=?1", [id])?;
        } else {
            inv = inv.sql("UPDATE load SET target=?1 WHERE id=?2", vec![Value::Text(target), Value::Integer(id)]);
            db.execute("UPDATE load SET target=?1 WHERE id=?2", rusqlite::params![J::from(alive).to_string(), id])?;
        }
    }
    Ok(inv)
}

/// A pasted copy of an element gets a copy of each of its loads (`map`: table -> old id -> new).
pub(crate) fn copy(db: &Connection, map: &HashMap<String, HashMap<i64, i64>>) -> Result<(), Error> {
    for (id, target) in targets(db)? {
        for k in keys(&target) {
            let Some((prefix, table, old)) = host(&k) else { continue };
            let Some(new) = map.get(table).and_then(|m| m.get(&old)).filter(|n| **n != old) else { continue };
            db.execute(
                "INSERT INTO load(lcase, kind, target, frame, dir, value, grp, locked, src, why) \
                 SELECT lcase, kind, ?1, frame, dir, value, grp, locked, src, why FROM load WHERE id=?2",
                rusqlite::params![format!("{prefix}{new}"), id],
            )?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GravityShape {
    /// Pa.
    Area(f64),
    /// N/m from station `x1` to `x2` (m from the member's start; no `x2`: to its end).
    Line { q1: f64, q2: f64, x1: f64, x2: Option<f64> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct GravityLoad {
    pub load_id: i64,
    pub case_id: i64,
    pub category: String,
    /// `p:slab:3`, `m:beam:4`, `p:wall:2`.
    pub target: String,
    pub shape: GravityShape,
    pub src: String,
}

impl GravityLoad {
    /// Snow and every imposed category; the rest here is permanent.
    pub fn imposed(&self) -> bool {
        self.category != "permanent"
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gravity {
    pub loads: Vec<GravityLoad>,
    /// Loads of gravity cases this reader cannot take: points, filters, horizontal directions.
    pub unread: Vec<i64>,
}

fn down(dir: &str) -> Option<f64> {
    match dir {
        "-z" => Some(1.0),
        "z" => Some(-1.0),
        _ => {
            let v: Vec<f64> = serde_json::from_str(dir).ok()?;
            let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
            (v.len() == 3 && v[0] == 0.0 && v[1] == 0.0 && n > 0.0).then(|| -v[2] / n)
        }
    }
}

impl Model {
    /// Loads of the permanent, imposed and snow cases, one entry per load and target.
    pub fn gravity_loads(&self) -> Result<Gravity, Error> {
        let cases = self.load_cases()?;
        let mut out = Gravity::default();
        for l in self.loads(None)? {
            let Some(case) = cases.iter().find(|c| c.id == l.lcase) else { continue };
            let c = case.category.as_str();
            if !(c == "permanent" || c == "snow" || c.starts_with("imposed_")) {
                continue;
            }
            let num = |k: &str| l.value.get(k).and_then(J::as_f64);
            let sign = if l.frame == "local" { None } else { down(&l.dir) };
            let shape = sign.and_then(|s| match l.kind.as_str() {
                "area" => num("p").map(|p| GravityShape::Area(s * p)),
                "line" => num("q1").map(|q1| GravityShape::Line {
                    q1: s * q1,
                    q2: s * num("q2").unwrap_or(q1),
                    x1: num("x1").unwrap_or(0.0),
                    x2: num("x2"),
                }),
                _ => None,
            });
            let Some(shape) = shape.filter(|_| !l.target.starts_with("filter:")) else {
                out.unread.push(l.id);
                continue;
            };
            let targets = match serde_json::from_str::<J>(&l.target) {
                Ok(J::Array(a)) => a.iter().filter_map(J::as_str).map(str::to_string).collect(),
                _ => vec![l.target.clone()],
            };
            for target in targets {
                out.loads.push(GravityLoad {
                    load_id: l.id,
                    case_id: case.id,
                    category: case.category.clone(),
                    target,
                    shape,
                    src: l.src.clone(),
                });
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use crate::{LayerSpec, Load, LoadCase, Model, PasteOpts, PlaceLevel, SlabSpec};

    fn loaded() -> (Model, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let l0 = m.add_level("A", 0.0).unwrap();
        let l1 = m.add_level("B", 3.0).unwrap();
        let st = m.add_slab_type("S 200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
        let slab = m.add_slab(&SlabSpec { level: l0, slab_type: st, offset: 0.0, outer, holes: vec![] }).unwrap();
        let c = LoadCase {
            id: 0,
            name: "G".into(),
            category: "permanent".into(),
            self_weight: false,
            note: String::new(),
            locked: false,
            src: "manual".into(),
        };
        let lcase = m.add_load_case(&c).unwrap();
        let l = Load {
            id: 0,
            lcase,
            kind: "area".into(),
            target: format!("p:slab:{slab}"),
            frame: "global".into(),
            dir: "-z".into(),
            value: serde_json::json!({"p": 2000.0}),
            grp: None,
            locked: false,
            src: "manual".into(),
            why: None,
        };
        m.add_load(&l).unwrap();
        (m, slab, l1)
    }

    #[test]
    fn a_deleted_slab_takes_its_loads_and_undo_brings_both_back() {
        let (mut m, slab, _) = loaded();
        let before = m.loads(None).unwrap();
        m.delete_slab(slab).unwrap();
        assert!(m.loads(None).unwrap().is_empty());
        m.undo().unwrap();
        assert_eq!(m.loads(None).unwrap(), before);
    }

    #[test]
    fn a_copied_slab_gets_its_own_loads() {
        let (mut m, slab, l1) = loaded();
        let clip = m.clip_copy(&[("slab", slab)]).unwrap();
        m.clip_paste(&clip, &PasteOpts { dx: 0.0, dy: 0.0, level: PlaceLevel::Base(l1) }).unwrap();
        let all = m.gravity_loads().unwrap().loads;
        assert_eq!(all.len(), 2);
        assert_ne!(all[0].target, all[1].target);
        assert_eq!(all[0].shape, all[1].shape);
        m.undo().unwrap();
        assert_eq!(m.loads(None).unwrap().len(), 1);
    }
}
