// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Stiffness, Poisson's ratio, yield stress and density of a material as the user gives them:
//! checked for wrong units, marked as given and with an optional source. The program has no
//! values of its own here; an empty one stays empty until somebody gives it.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::field_err::FieldErr;
use crate::materials::{insert_spec_ignore, row_id, usage};
use crate::ops::Inv;
use crate::{material_defaults, Error, Model};

/// Longest source text, characters.
const SOURCE_MAX: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatKey {
    E,
    Poisson,
    Yield,
    Density,
}

impl MatKey {
    pub const ALL: [MatKey; 4] = [MatKey::E, MatKey::Poisson, MatKey::Yield, MatKey::Density];

    /// Key in questions, commands and in the stored marks; it names the unit.
    pub fn id(self) -> &'static str {
        ["e_gpa", "poisson", "yield_mpa", "density_kg_m3"][self as usize]
    }

    pub fn word(self) -> &'static str {
        ["stiffness E", "Poisson's ratio", "yield stress", "density"][self as usize]
    }

    pub fn unit(self) -> &'static str {
        ["GPa", "", "MPa", "kg/m3"][self as usize]
    }

    /// SI value of one shown unit.
    pub fn scale(self) -> f64 {
        [1e9, 1.0, 1e6, 1.0][self as usize]
    }

    /// Plausible values in the shown unit, wide enough for every solid: they catch a value typed
    /// in another unit, nothing more.
    pub fn range(self) -> (f64, f64) {
        [(0.001, 2000.0), (0.0, 0.499), (0.01, 20_000.0), (1.0, 25_000.0)][self as usize]
    }

    /// SI value in the shown unit, without the last digits that the conversion adds.
    pub fn shown(self, si: f64) -> f64 {
        let v = si / self.scale();
        format!("{v:.11e}").parse().unwrap_or(v)
    }

    pub fn check(self, si: f64) -> Result<(), Error> {
        let (v, (lo, hi)) = (self.shown(si), self.range());
        if v.is_finite() && v >= lo && v <= hi {
            return Ok(());
        }
        Err(FieldErr::MaterialRange { key: self, value: v }.into())
    }
}

/// A new value; `None` clears it.
#[derive(Clone, Debug, PartialEq)]
pub struct MatSet {
    pub key: MatKey,
    pub si: Option<f64>,
    /// Where the value comes from, in the user's words; may be empty.
    pub source: String,
}

/// A stored value and what is known about its origin.
#[derive(Clone, Debug, PartialEq)]
pub struct MatValue {
    pub key: MatKey,
    pub si: Option<f64>,
    /// Given or confirmed by the user, not only present in the project.
    pub given: bool,
    /// Entered by the AI agent and not yet confirmed by the user.
    pub agent: bool,
    /// Taken from the program's build-up catalogue with the material, nobody's own word.
    pub catalogue: bool,
    pub source: String,
}

/// Who writes values.
#[derive(Clone, Copy, PartialEq)]
enum By {
    User,
    Agent,
    Catalogue,
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-10 * a.abs().max(b.abs())
}

/// Each value alone, then the pair that can only be wrong together.
pub fn check_material_values(values: &[(MatKey, Option<f64>)]) -> Result<(), Error> {
    let of = |k: MatKey| values.iter().find(|v| v.0 == k).and_then(|v| v.1);
    for (k, v) in values {
        if let Some(v) = v {
            k.check(*v)?;
        }
    }
    match of(MatKey::Yield).zip(of(MatKey::E)) {
        Some((fy, e)) if fy >= e => Err(FieldErr::MaterialYield.into()),
        _ => Ok(()),
    }
}

/// Reads `{"e_gpa": 210, "poisson": 0.3, "yield_mpa": 235, "density_kg_m3": 7850, "source": ..}`.
/// `null` clears a value; `source` is one text, or one text per value.
pub fn material_values_from_json(v: &Value) -> Result<Vec<MatSet>, Error> {
    let bad = |m: String| Err(Error::Invalid(m));
    let known = MatKey::ALL.map(MatKey::id).join(", ");
    let Some(o) = v.as_object() else {
        return bad(format!("material values: an object with {known}, source"));
    };
    let source = &v["source"];
    let mut out = vec![];
    for (name, x) in o {
        if name == "source" {
            continue;
        }
        let Some(key) = MatKey::ALL.into_iter().find(|k| k.id() == name) else {
            return bad(format!("material values: '{name}' is not known, possible are {known}, source"));
        };
        let si = match x {
            Value::Null => None,
            x => match x.as_f64() {
                Some(n) => Some(n * key.scale()),
                None => return bad(format!("{name}: a number is needed")),
            },
        };
        let source = match source {
            Value::Null => "",
            Value::String(s) => s.trim(),
            Value::Object(m) => m.get(name).and_then(Value::as_str).unwrap_or("").trim(),
            _ => return bad("source: a text, or one text for each value".into()),
        };
        if source.chars().count() > SOURCE_MAX {
            return bad(format!("source: at most {SOURCE_MAX} characters"));
        }
        out.push(MatSet { key, si, source: source.into() });
    }
    if out.is_empty() {
        return bad(format!("material values: give at least one of {known}"));
    }
    Ok(out)
}

/// The stored values as [`material_values_from_json`] reads them; `unconfirmed` names those that
/// nobody has given or confirmed.
pub fn material_values_to_json(values: &[MatValue]) -> Value {
    let (mut o, mut source, mut open, mut by_ai) = (Map::new(), Map::new(), vec![], vec![]);
    for v in values {
        o.insert(v.key.id().into(), json!(v.si.map(|x| v.key.shown(x))));
        if !v.source.is_empty() {
            source.insert(v.key.id().into(), json!(v.source));
        }
        if v.si.is_some() && !v.given {
            open.push(v.key.id());
        }
        if v.agent {
            by_ai.push(v.key.id());
        }
    }
    if !source.is_empty() {
        o.insert("source".into(), Value::Object(source));
    }
    if !open.is_empty() {
        o.insert("unconfirmed".into(), json!(open));
    }
    if !by_ai.is_empty() {
        o.insert("entered_by_ai".into(), json!(by_ai));
    }
    Value::Object(o)
}

/// Additive and idempotent; runs on every open from `materials::migrate` (DDL only).
pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    let n: i64 =
        db.query_row("SELECT count(*) FROM pragma_table_info('material') WHERE name='given'", [], |r| r.get(0))?;
    if n == 0 {
        db.execute_batch("ALTER TABLE material ADD COLUMN given TEXT")?;
    }
    Ok(())
}

/// Row of a material that exists as a row or as a text in use, with its undo record.
pub(crate) fn row_for_values(db: &Connection, name: &str) -> Result<(i64, Inv), Error> {
    if let Some(id) = row_id(db, name)? {
        return Ok((id, Inv::default().restore(db, "material", "id", id)?));
    }
    if usage(db, name)?.is_empty() {
        return Err(Error::Invalid(format!("material: no material '{name}'")));
    }
    insert_spec_ignore(db, &material_defaults(name))?;
    let id = db.last_insert_rowid();
    Ok((id, Inv::default().delete("material", "id", id)))
}

impl Model {
    /// The four values of a material in the order of [`MatKey::ALL`]. A mark counts only while
    /// the value is the one that was given, so any other edit of the value takes it away.
    pub fn material_values(&self, name: &str) -> Result<[MatValue; 4], Error> {
        type Row = ([Option<f64>; 4], Option<String>);
        let row: Option<Row> = self
            .db
            .query_row("SELECT e_mod, poisson, fy, density, given FROM material WHERE name=?1", [name], |r| {
                Ok(([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?], r.get(4)?))
            })
            .optional()?;
        let (si, marks) = row.unwrap_or_default();
        let marks: Value = marks.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        Ok(MatKey::ALL.map(|key| {
            let (si, mark) = (si[key as usize], &marks[key.id()]);
            let marked = si.zip(mark["si"].as_f64()).is_some_and(|(a, b)| same(a, b));
            let agent = marked && mark["by"] == "agent";
            let source = mark["source"].as_str().filter(|_| marked).unwrap_or("").to_string();
            let catalogue = marked && mark["by"] == "catalogue";
            MatValue { key, si, given: marked && !agent && !catalogue, agent, catalogue, source }
        }))
    }

    /// Whose figure the density of a material is, as the catalog key that words it, and the
    /// source the user wrote. A material with no stored density takes the program's typical one.
    pub fn density_origin(&self, name: &str) -> Result<(&'static str, String), Error> {
        let v = self.material_values(name)?[MatKey::Density as usize].clone();
        let key = match v.si {
            _ if v.agent => "materials.mat.value_agent",
            _ if v.catalogue => "materials.mat.value_catalogue",
            _ if v.given => "materials.mat.value_own",
            Some(d) if crate::typical_density_class(name, d).is_none() => "materials.mat.value_unsourced",
            _ => "materials.mat.value_typical",
        };
        Ok((key, v.source))
    }

    /// Sets values that the user gave or confirmed, one undo step for all of them. The same
    /// values with the same sources again change nothing.
    pub fn set_material_values(&mut self, name: &str, set: &[MatSet]) -> Result<(), Error> {
        self.write_material_values(name, set, By::User)
    }

    /// Marks the density a new material row took from the program's build-up catalogue. A value
    /// somebody gave keeps its mark; one outside the plausible range is left unmarked.
    pub fn set_material_density_from_catalogue(&mut self, name: &str, si: f64) -> Result<(), Error> {
        if MatKey::Density.check(si).is_err() {
            return Ok(());
        }
        let set = MatSet { key: MatKey::Density, si: Some(si), source: String::new() };
        self.write_material_values(name, &[set], By::Catalogue)
    }

    /// Values an AI agent stores: marked as such, never as given by the user. A value the user
    /// gave stays theirs while neither the number nor its source changes.
    pub fn set_material_values_by_agent(&mut self, name: &str, set: &[MatSet]) -> Result<(), Error> {
        self.write_material_values(name, set, By::Agent)
    }

    fn write_material_values(&mut self, name: &str, set: &[MatSet], by: By) -> Result<(), Error> {
        let old = self.material_values(name)?;
        let mut new = old.clone();
        for s in set {
            let v = &mut new[s.key as usize];
            let kept = v.si.zip(s.si).is_some_and(|(a, b)| same(a, b));
            let source = s.source.trim();
            if by == By::Catalogue && (v.given || v.agent) {
                continue;
            }
            if by == By::Agent && kept && v.given && (source.is_empty() || source == v.source) {
                continue;
            }
            if !kept {
                v.si = s.si;
            }
            v.given = by == By::User && s.si.is_some();
            v.agent = by == By::Agent && s.si.is_some();
            v.catalogue = by == By::Catalogue && s.si.is_some();
            v.source = if s.si.is_some() { source.to_string() } else { String::new() };
        }
        // a value that came from a file is judged only when it is given
        let has = |k: MatKey| set.iter().any(|s| s.key == k);
        let judged = |v: &&MatValue| {
            has(v.key) || (matches!(v.key, MatKey::E | MatKey::Yield) && (has(MatKey::E) || has(MatKey::Yield)))
        };
        let judged: Vec<_> = new.iter().filter(judged).map(|v| (v.key, v.si)).collect();
        check_material_values(&judged)?;
        if new == old {
            return Ok(());
        }
        let mut marks = Map::new();
        for v in new.iter().filter(|v| v.given || v.agent || v.catalogue) {
            let mut mark = json!({ "si": v.si, "source": v.source });
            if v.agent {
                mark["by"] = json!("agent");
            }
            if v.catalogue {
                mark["by"] = json!("catalogue");
            }
            marks.insert(v.key.id().into(), mark);
        }
        let marks = (!marks.is_empty()).then(|| Value::Object(marks).to_string());
        let density = has(MatKey::Density);
        // a shear modulus stored on its own belongs to the old stiffness and ratio
        let shear = [MatKey::E, MatKey::Poisson].iter().any(|k| new[*k as usize].si != old[*k as usize].si);
        let (name, si) = (name.to_string(), new.map(|v| v.si));
        self.op("material_mech", move |db| {
            let (id, inv) = row_for_values(db, &name)?;
            db.execute(
                "UPDATE material SET e_mod=?2, poisson=?3, fy=?4, given=?5 WHERE id=?1",
                params![id, si[0], si[1], si[2], marks],
            )?;
            if shear {
                db.execute("UPDATE material SET g_mod=NULL WHERE id=?1", params![id])?;
            }
            // a row just made from a text keeps the density of its class
            if density {
                db.execute("UPDATE material SET density=?2 WHERE id=?1", params![id, si[3]])?;
            }
            Ok(((), id, inv))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steel() -> Model {
        let mut m = Model::open(":memory:").unwrap();
        m.add_material(&material_defaults("Steel part")).unwrap();
        m
    }

    fn give(m: &mut Model, v: Value) -> Result<(), Error> {
        m.set_material_values("Steel part", &material_values_from_json(&v)?)
    }

    #[test]
    fn given_values_are_marked_with_their_source_in_one_undo_step() {
        let mut m = steel();
        let before = m.material_values("Steel part").unwrap();
        assert!(before.iter().all(|v| !v.given), "nothing is given in a new project");
        let all = json!({"e_gpa": 210, "poisson": 0.3, "yield_mpa": 235, "source": "mill certificate 12"});
        give(&mut m, all.clone()).unwrap();
        let v = m.material_values("Steel part").unwrap();
        let mech = m.material_mech("Steel part").unwrap();
        assert_eq!((mech.e, mech.nu, mech.fy), (Some(210e9), Some(0.3), Some(235e6)));
        assert!(v[..3].iter().all(|v| v.given && v.source == "mill certificate 12"));
        assert!(!v[3].given, "the density was not given");
        // the same again is no undo step of its own
        let head = m.change_head();
        give(&mut m, all).unwrap();
        assert_eq!(m.change_head(), head);
        m.undo().unwrap();
        assert_eq!(m.material_values("Steel part").unwrap(), before);
    }

    #[test]
    fn what_the_agent_stores_is_never_the_users_until_confirmed() {
        let mut m = steel();
        give(&mut m, json!({"e_gpa": 210, "source": "certificate 7"})).unwrap();
        let ai = |m: &mut Model, v: Value| m.set_material_values_by_agent("Steel part", &material_values_from_json(&v).unwrap());
        ai(&mut m, json!({"e_gpa": 210, "yield_mpa": 235, "source": {"yield_mpa": "sheet 2"}})).unwrap();
        let v = m.material_values("Steel part").unwrap();
        assert!(v[0].given && !v[0].agent && v[0].source == "certificate 7", "{v:?}");
        assert!(!v[2].given && v[2].agent && v[2].source == "sheet 2", "{v:?}");
        ai(&mut m, json!({"e_gpa": 200})).unwrap();
        let v = m.material_values("Steel part").unwrap();
        assert!(!v[0].given && v[0].agent && v[0].source.is_empty(), "{v:?}");
        give(&mut m, json!({"yield_mpa": 235, "source": "sheet 2"})).unwrap();
        let v = m.material_values("Steel part").unwrap();
        assert!(v[2].given && !v[2].agent, "{v:?}");
    }

    #[test]
    fn a_mark_lasts_as_long_as_the_value_it_was_given_for() {
        let mut m = steel();
        give(&mut m, json!({"yield_mpa": 355, "density_kg_m3": 7850})).unwrap();
        let mut spec = m.material("Steel part").unwrap().spec;
        assert!(m.material_values("Steel part").unwrap()[3].given);
        spec.density = Some(7800.0);
        m.set_material("Steel part", &spec).unwrap();
        let v = m.material_values("Steel part").unwrap();
        assert!(!v[3].given && v[2].given, "only the changed value loses its mark");
        give(&mut m, json!({"yield_mpa": null})).unwrap();
        let v = &m.material_values("Steel part").unwrap()[2];
        assert_eq!((v.si, v.given), (None, false));
    }

    #[test]
    fn values_in_a_wrong_unit_are_refused_and_change_nothing() {
        let mut m = steel();
        let head = m.change_head();
        for bad in [
            json!({"e_gpa": 210_000}),
            json!({"poisson": 0.5}),
            json!({"poisson": -0.1}),
            json!({"yield_mpa": 235e6}),
            json!({"density_kg_m3": 0}),
            json!({"e_gpa": 0.2, "yield_mpa": 235}),
            json!({"yield_mpa": "235"}),
            json!({"yield": 235}),
            json!({"source": "a book"}),
            json!({}),
        ] {
            assert!(give(&mut m, bad.clone()).is_err(), "{bad}");
        }
        assert_eq!(m.change_head(), head);
        // the second value is judged against the stored first one
        give(&mut m, json!({"e_gpa": 0.2})).unwrap();
        let e = give(&mut m, json!({"yield_mpa": 235})).unwrap_err();
        assert!(matches!(e, Error::Field(FieldErr::MaterialYield)));
        assert!(m.set_material_values("nowhere", &[]).is_ok());
        let one = MatSet { key: MatKey::E, si: Some(1e9), source: String::new() };
        assert!(m.set_material_values("nowhere", &[one]).is_err());
    }

    #[test]
    fn the_written_form_reads_back_and_names_what_nobody_confirmed() {
        let mut m = steel();
        give(&mut m, json!({"e_gpa": 69.3, "source": {"e_gpa": "test report"}})).unwrap();
        let j = material_values_to_json(&m.material_values("Steel part").unwrap());
        assert_eq!(j["e_gpa"], 69.3);
        assert_eq!(j["source"]["e_gpa"], "test report");
        assert_eq!(j["yield_mpa"], Value::Null);
        let density = m.material("Steel part").unwrap().spec.density;
        assert_eq!(j["unconfirmed"].is_array(), density.is_some());
    }
}
