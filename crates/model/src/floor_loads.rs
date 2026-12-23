// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stored gravity loads as calculations read them: characteristic values, SI, downwards positive.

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

/// Copies of elements get copies of their loads; every copy path ends here. `pairs`: (table, old, new).
/// A new element that already has loads (a group instance updated in place) is left as it is.
pub(crate) fn copy(db: &Connection, pairs: &[(&str, i64, i64)]) -> Result<(), Error> {
    let rows = targets(db)?;
    let had: Vec<(&str, i64)> =
        rows.iter().flat_map(|r| keys(&r.1)).filter_map(|k| host(&k).map(|h| (h.1, h.2))).collect();
    for (id, target) in &rows {
        for k in keys(target) {
            let Some((prefix, table, of)) = host(&k) else { continue };
            for (_, _, new) in pairs.iter().filter(|p| p.0 == table && p.1 == of && p.2 != of) {
                if !had.contains(&(table, *new)) {
                    insert_as(db, *id, &format!("{prefix}{new}"), None)?;
                }
            }
        }
    }
    Ok(())
}

/// A copy of load `id` on `target`, with `value` in place of its own.
fn insert_as(db: &Connection, id: i64, target: &str, value: Option<&J>) -> Result<i64, Error> {
    db.execute(
        "INSERT INTO load(lcase, kind, target, frame, dir, value, grp, locked, src, why) \
         SELECT lcase, kind, ?1, frame, dir, COALESCE(?3, value), grp, locked, src, why FROM load WHERE id=?2",
        rusqlite::params![target, id, value.map(J::to_string)],
    )?;
    Ok(db.last_insert_rowid())
}

/// The values of a line load on the two parts of a member of length `len` cut at `t`.
fn cut_line(v: &J, t: f64, len: f64) -> (Option<J>, Option<J>) {
    const EPS: f64 = 1e-6;
    let num = |k: &str| v.get(k).and_then(J::as_f64);
    let (q1, x1, x2) = (num("q1").unwrap_or(0.0), num("x1").unwrap_or(0.0), num("x2"));
    let q2 = num("q2").unwrap_or(q1);
    let end = x2.unwrap_or(len);
    let at = q1 + (q2 - q1) * ((t - x1) / (end - x1).max(EPS)).clamp(0.0, 1.0);
    let part = |q1: f64, q2: f64, x1: f64, x2: Option<f64>| {
        let mut v = serde_json::json!({ "q1": q1, "q2": q2, "x1": x1 });
        if let Some(x2) = x2 {
            v["x2"] = J::from(x2);
        }
        v
    };
    let left = (x1 < t - EPS).then(|| part(q1, if end > t { at } else { q2 }, x1, x2.map(|e| e.min(t))));
    let right = (end > t + EPS).then(|| part(if x1 < t { at } else { q1 }, q2, (x1 - t).max(0.0), x2.map(|e| e - t)));
    (left, right)
}

/// A point load stays on the part that holds its station, counted from that part's start.
fn cut_point(v: &J, t: f64) -> (Option<J>, Option<J>) {
    let x = v.get("x").and_then(J::as_f64).unwrap_or(0.0);
    if x <= t {
        return (Some(v.clone()), None);
    }
    let mut right = v.clone();
    right["x"] = J::from(x - t);
    (None, Some(right))
}

/// A split element: both parts carry the load, per m2 as it was, per m each over its own length.
pub(crate) fn split(db: &Connection, table: &str, old: i64, new: i64, t: f64, len: f64) -> Result<Inv, Error> {
    let mut inv = Inv::default();
    for (id, target) in targets(db)? {
        let all = keys(&target);
        let Some(key) = all.iter().find(|k| host(k).is_some_and(|h| h.1 == table && h.2 == old)) else { continue };
        let Some((prefix, ..)) = host(key) else { continue };
        let (kind, text): (String, String) =
            db.query_row("SELECT kind, value FROM load WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let value: J = serde_json::from_str(&text).map_err(|e| Error::Invalid(format!("load {id}: {e}")))?;
        let (left, right) = match kind.as_str() {
            "line" if len > 0.0 => cut_line(&value, t, len),
            "point" if len > 0.0 => cut_point(&value, t),
            // uniform over the element: each part keeps it as it was
            "area" | "temp" => (Some(value.clone()), Some(value)),
            other => return Err(Error::Invalid(format!("load {id} ({other}) cannot be shared between two parts"))),
        };
        // the new rows first, so that no id of a deleted row is used again
        if let Some(v) = &right {
            let n = insert_as(db, id, &format!("{prefix}{new}"), Some(v))?;
            inv = inv.delete("load", "id", n);
        }
        let rest: Vec<String> = all.iter().filter(|k| *k != key).cloned().collect();
        if let Some(v) = left.as_ref().filter(|_| !rest.is_empty()) {
            let n = insert_as(db, id, key, Some(v))?;
            inv = inv.delete("load", "id", n);
        }
        inv = inv.delete("load", "id", id).restore(db, "load", "id", id)?;
        match (&left, rest.is_empty()) {
            (Some(v), true) => {
                db.execute("UPDATE load SET value=?1 WHERE id=?2", rusqlite::params![v.to_string(), id])?;
            }
            (None, true) => {
                db.execute("DELETE FROM load WHERE id=?1", [id])?;
            }
            _ => {
                let one = if rest.len() == 1 { rest[0].clone() } else { J::from(rest).to_string() };
                db.execute("UPDATE load SET target=?1 WHERE id=?2", rusqlite::params![one, id])?;
            }
        }
    }
    Ok(inv)
}

/// Ids of the loads that name the element: what an edit has to save before it splits it.
pub(crate) fn loads_on(db: &Connection, table: &str, id: i64) -> Result<Vec<i64>, Error> {
    let named = |t: &str| keys(t).iter().any(|k| host(k).is_some_and(|h| h.1 == table && h.2 == id));
    Ok(targets(db)?.into_iter().filter(|r| named(&r.1)).map(|r| r.0).collect())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GravityShape {
    /// Pa.
    Area(f64),
    /// N/m from station `x1` to `x2` (m from the member's start; no `x2`: to its end).
    Line { q1: f64, q2: f64, x1: f64, x2: Option<f64> },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GravityPart {
    Permanent,
    Imposed,
    Snow,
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
    pub fn part(&self) -> GravityPart {
        match self.category.as_str() {
            "permanent" => GravityPart::Permanent,
            "snow" => GravityPart::Snow,
            _ => GravityPart::Imposed,
        }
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
    use crate::{
        BeamJoin, BeamSpec, GravityShape, LayerSpec, Load, LoadCase, MemberShape, Model, SlabSpec, Spacing, Target,
        WallSpec,
    };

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

    /// Stored loads in N: slab area by its outline, line loads over their own stretch.
    fn total(m: &Model) -> f64 {
        let length = |table: &str, id: &str| -> f64 {
            let sql = format!("SELECT ax, ay, bx, by FROM {table} WHERE id={id}");
            let p: (f64, f64, f64, f64) =
                m.db.query_row(&sql, [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
            (p.2 - p.0).hypot(p.3 - p.1)
        };
        let one = |l: &crate::GravityLoad| {
            let (kind, id) = l.target.rsplit_once(':').unwrap();
            match l.shape {
                GravityShape::Area(p) => {
                    let rings = m.slab_rings(id.parse().unwrap()).unwrap();
                    let r = &rings[0];
                    let twice: f64 =
                        (0..r.len()).map(|i| r[i].0 * r[(i + 1) % r.len()].1 - r[(i + 1) % r.len()].0 * r[i].1).sum();
                    p * twice.abs() / 2.0
                }
                GravityShape::Line { q1, q2, x1, x2 } => {
                    let table = if kind == "p:wall" { "wall" } else { "beam" };
                    (q1 + q2) / 2.0 * (x2.unwrap_or_else(|| length(table, id)) - x1)
                }
            }
        };
        m.gravity_loads().unwrap().loads.iter().map(one).sum()
    }

    /// 2 kN/m2 on a 6 x 6 slab, 4 kN/m on a beam, on a wall and again from 1 m to 5 m of it:
    /// 72 + 24 + 24 + 16 = 136 kN.
    fn four_loads() -> (Model, i64, i64, i64, i64) {
        let (mut m, slab, l1) = loaded();
        let l0 = m.level_list().unwrap()[0].0;
        let wt = m.add_wall_type("W 200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let wall = WallSpec {
            a: (0.0, 8.0),
            b: (6.0, 8.0),
            level: l0,
            base_offset: 0.0,
            height: 2.8,
            wall_type: wt,
            offset0: None,
        };
        let wall = m.add_wall(&wall).unwrap();
        let bt = m.add_member_type("B", &MemberShape::Rect { b: 0.25, h: 0.4 }, "Concrete").unwrap();
        let beam = BeamSpec {
            level: l0,
            member_type: bt,
            a: (0.0, 10.0, 3.0),
            b: (6.0, 10.0, 3.0),
            bulge: 0.0,
            yjust: Default::default(),
            zjust: Default::default(),
            rotation: 0.0,
            start_ext: 0.0,
            end_ext: 0.0,
            join_start: BeamJoin::None,
            join_end: BeamJoin::None,
            top_level: None,
        };
        let beam = m.add_beam(&beam).unwrap();
        let lcase = m.load_cases().unwrap()[0].id;
        let first = m.loads(None).unwrap()[0].clone();
        for (target, value) in [
            (format!("m:beam:{beam}"), serde_json::json!({"q1": 4000.0})),
            (format!("p:wall:{wall}"), serde_json::json!({"q1": 4000.0})),
            (format!("p:wall:{wall}"), serde_json::json!({"q1": 4000.0, "x1": 1.0, "x2": 5.0})),
        ] {
            m.add_load(&Load { lcase, kind: "line".into(), target, value, ..first.clone() }).unwrap();
        }
        assert!((total(&m) - 136_000.0).abs() < 1.0, "{}", total(&m));
        (m, slab, wall, beam, l1)
    }

    fn all(slab: i64, wall: i64, beam: i64) -> [Target; 3] {
        [Target::Slab(slab), Target::Wall(wall), Target::Beam(beam)]
    }

    #[test]
    fn every_copy_carries_the_loads_and_undo_takes_them_back() {
        let (mut m, slab, wall, beam, l1) = four_loads();
        let ts = all(slab, wall, beam);
        let check = |m: &mut Model, times: f64, what: &str| {
            assert!((total(m) - times * 136_000.0).abs() < 1.0, "{what}: {}", total(m));
            m.undo().unwrap();
            assert!((total(m) - 136_000.0).abs() < 1.0, "undo of {what}: {}", total(m));
        };
        m.copy_elements(&ts, &[(20.0, 0.0)]).unwrap();
        check(&mut m, 2.0, "copy");
        m.mirror_elements(&ts, (20.0, 0.0), (20.0, 1.0), true).unwrap();
        check(&mut m, 2.0, "mirror copy");
        m.array_linear(&ts, 3, Spacing::Step((20.0, 0.0))).unwrap();
        check(&mut m, 3.0, "array");
        let clip = m.clip_copy(&[("slab", slab)]).unwrap();
        m.clip_paste_levels(&clip, &[l1]).unwrap();
        assert!((total(&m) - 208_000.0).abs() < 1.0, "storey copy: {}", total(&m));
        m.move_elements(&ts, (1.0, 1.0)).unwrap();
        assert!((total(&m) - 208_000.0).abs() < 1.0, "move: {}", total(&m));
    }

    #[test]
    fn a_point_load_goes_to_the_part_that_holds_it() {
        let (mut m, _, _, beam, _) = four_loads();
        let lcase = m.load_cases().unwrap()[0].id;
        let first = m.loads(None).unwrap()[0].clone();
        let value = serde_json::json!({"f": 5000.0, "x": 4.0});
        let l = Load { lcase, kind: "point".into(), target: format!("m:beam:{beam}"), value, ..first };
        m.add_load(&l).unwrap();
        let new = m.split_line("beam", beam, (2.0, 10.0)).unwrap();
        let points: Vec<Load> = m.loads(None).unwrap().into_iter().filter(|l| l.kind == "point").collect();
        assert_eq!(points.len(), 1);
        assert_eq!(points[0].target, format!("m:beam:{new}"));
        assert_eq!(points[0].value["x"].as_f64(), Some(2.0));
        // moment about the old start: the new part begins 2 m along
        assert_eq!(points[0].value["f"].as_f64().unwrap() * (2.0 + 2.0), 5000.0 * 4.0);
        // at the cut it stays on one part
        m.undo().unwrap();
        m.split_line("beam", beam, (4.0, 10.0)).unwrap();
        let points: Vec<Load> = m.loads(None).unwrap().into_iter().filter(|l| l.kind == "point").collect();
        assert_eq!(points.len(), 1);
        assert_eq!((points[0].target.clone(), points[0].value["x"].as_f64()), (format!("m:beam:{beam}"), Some(4.0)));
    }

    #[test]
    fn a_split_shares_the_loads_and_changes_no_total() {
        let (mut m, slab, wall, beam, _) = four_loads();
        let same = |m: &Model, rows: usize, what: &str| {
            assert!((total(m) - 136_000.0).abs() < 1.0, "{what}: {}", total(m));
            assert_eq!(m.loads(None).unwrap().len(), rows, "{what}");
        };
        m.split_slab(slab, (3.0, -1.0), (3.0, 7.0)).unwrap();
        same(&m, 5, "slab");
        m.undo().unwrap();
        same(&m, 4, "slab undone");
        m.split_wall_at(wall, (2.0, 8.0)).unwrap();
        same(&m, 6, "wall");
        m.undo().unwrap();
        same(&m, 4, "wall undone");
        m.split_wall(wall, 5.5).unwrap();
        same(&m, 5, "wall at its end part");
        m.undo().unwrap();
        same(&m, 4, "that undone");
        m.split_line("beam", beam, (2.0, 10.0)).unwrap();
        same(&m, 5, "beam");
        m.undo().unwrap();
        same(&m, 4, "beam undone");
    }
}
