// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A nested part swapped on one instance only (a door's handle or leaf): the instance keeps its
//! type; the choice is the instance value `nest:<nest>="Family:Type"`, so geometry, export and
//! schedules that resolve the instance follow it. A family that is not nested yet is embedded in
//! the parent family's text in the same undo step (other instances do not change).

use ddc_geom::component::doc::FamDoc;
use ddc_geom::component::ext::{nest_key, split_target};
use ddc_geom::component::{parts, Family, Value};

use crate::components::{library_source, type_of};
use crate::{Error, Model};

/// One nested part of an instance.
#[derive(Clone, Debug, PartialEq)]
pub struct NestPart {
    /// The nest's name in the family.
    pub name: String,
    /// What it shows now: `Family` or `Family:Type`.
    pub target: String,
    /// Swapped on this instance only.
    pub swapped: bool,
}

fn target_text(fam: &str, ty: &Option<String>) -> String {
    match ty {
        Some(t) => format!("{fam}:{t}"),
        None => fam.to_string(),
    }
}

impl Model {
    /// Nested parts of component `comp` (top level), in family order.
    pub fn nest_parts(&self, comp: i64) -> Result<Vec<NestPart>, Error> {
        let s = self.component(comp)?;
        let (_, f, tv) = type_of(&self.db, s.ctype)?;
        let r = f.resolve(&tv, &s.values).map_err(|e| Error::Invalid(e.to_string()))?;
        let mut out = vec![];
        for n in &f.ext.nests {
            let Ok((c, ty)) = f.ext.nest_target(n, &r) else { continue };
            out.push(NestPart {
                name: n.name.clone(),
                target: target_text(&c.name, &ty),
                swapped: s.values.iter().any(|v| v.0 == nest_key(&n.name)),
            });
        }
        Ok(out)
    }

    /// What nest `nest` of `comp` can become: (target, already nested in the family). Types of
    /// the nested families of the same category first, then project families and built-in parts
    /// of that category (embedded on swap). The current target is left out.
    pub fn nest_swap_choices(&self, comp: i64, nest: &str) -> Result<Vec<(String, bool)>, Error> {
        let s = self.component(comp)?;
        let (_, f, tv) = type_of(&self.db, s.ctype)?;
        let n = f.ext.nests.iter().find(|n| n.name == nest).ok_or_else(|| no_nest(nest))?;
        let r = f.resolve(&tv, &s.values).map_err(|e| Error::Invalid(e.to_string()))?;
        let (cur, cur_ty) = f.ext.nest_target(n, &r).map_err(|e| Error::Invalid(e.to_string()))?;
        let now = target_text(&cur.name, &cur_ty);
        let mut out: Vec<(String, bool)> = vec![];
        for c in f.ext.children.iter().filter(|c| c.category == cur.category) {
            if c.types.is_empty() {
                out.push((c.name.clone(), true));
            }
            out.extend(c.types.iter().map(|t| (format!("{}:{}", c.name, t.name), true)));
        }
        let mut other = |name: &str, text: &str| {
            let fits = Family::parse(text).is_ok_and(|g| g.category == cur.category);
            if fits && f.ext.child(name).is_none() && !out.iter().any(|o| o.0 == name) {
                out.push((name.to_string(), false));
            }
        };
        for (_, name) in self.families()? {
            if name != f.name {
                if let Ok(Some(def)) = self.family_def_by_name(&name) {
                    other(&name, &def);
                }
            }
        }
        for (name, text) in parts::sources() {
            other(name, text);
        }
        out.retain(|o| o.0 != now);
        Ok(out)
    }

    /// Nest `nest` of component `comp` becomes `to` (`Family` or `Family:Type`) on this instance
    /// only; `None` takes the swap back. One undo step.
    pub fn swap_nested(&mut self, comp: i64, nest: &str, to: Option<&str>) -> Result<(), Error> {
        let key = nest_key(nest);
        let run = |m: &mut Model| -> Result<(), Error> {
            let s = m.component(comp)?;
            let (fid, f, _) = type_of(&m.db, s.ctype)?;
            if !f.ext.nests.iter().any(|n| n.name == nest) {
                return Err(no_nest(nest));
            }
            let old = s.values.iter().find(|v| v.0 == key).map(|v| v.1.clone());
            if old == to.map(|t| Value::Text(t.to_string())) {
                return Err(Error::Invalid(format!("{nest} already shows {}", to.unwrap_or("its family's part"))));
            }
            if let Some(to) = to {
                let (fam, _) = split_target(to);
                if f.ext.child(&fam).is_none() {
                    let text = m.nest_source(&fam)?;
                    let def: String =
                        m.db.query_row("SELECT def FROM comp_family WHERE id=?1", [fid], |r| r.get(0))?;
                    let mut doc = FamDoc::new(def);
                    doc.add_nested(&text).map_err(|e| Error::Invalid(e.to_string()))?;
                    m.reload_family(fid, doc.text())?;
                }
            }
            let mut s = m.component(comp)?;
            s.values.retain(|v| v.0 != key);
            if let Some(to) = to {
                s.values.push((key.clone(), Value::Text(to.to_string())));
            }
            m.mep_update_device(comp, &s)
        };
        if self.db.is_autocommit() {
            self.atomic("comp_nest_swap", run)
        } else {
            run(self)
        }
    }

    /// Definition text of a family to nest: a project family, a built-in part or a library family.
    fn nest_source(&self, name: &str) -> Result<String, Error> {
        if let Some(d) = self.family_def_by_name(name)? {
            return Ok(d);
        }
        parts::source(name)
            .or_else(|| library_source(name))
            .map(str::to_string)
            .ok_or_else(|| Error::Invalid(format!("no family {name} to nest")))
    }

    fn family_def_by_name(&self, name: &str) -> Result<Option<String>, Error> {
        use rusqlite::OptionalExtension;
        Ok(self.db.query_row("SELECT def FROM comp_family WHERE name=?1", [name], |r| r.get(0)).optional()?)
    }
}

fn no_nest(nest: &str) -> Error {
    Error::Invalid(format!("the family has no nested part {nest}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CompSpec;

    const TABLE: &str = r#"family NestTable
category furniture
param LegH length type 700mm
nest L1 Leg type(Round) at(0, 0, 0) set(H = LegH)
begin
family Leg
category furniture
param H length type 500mm
param S length type 50mm
extrude Post rect(0, 0, S, S) z(0, H)
type "Round" S=40mm
type "Square" S=60mm
end
type "T1"
"#;
    const KNOB: &str = "family Knob\ncategory furniture\nparam D length type 100mm\nextrude Ball rect(0, 0, D, D) z(0, D)\ntype \"K\"\n";

    fn setup() -> (Model, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L0", 0.0).unwrap();
        let fid = m.load_family(TABLE).unwrap();
        let t = m.comp_types(fid).unwrap()[0].0;
        let a = m.add_component(&CompSpec::at(lv, t, 0.0, 0.0)).unwrap();
        let b = m.add_component(&CompSpec::at(lv, t, 2.0, 0.0)).unwrap();
        (m, a, b)
    }

    fn vol(m: &Model, c: i64) -> f64 {
        m.component_built(c, ddc_geom::component::Lod::Medium).unwrap().2.volume
    }

    #[test]
    fn one_instance_gets_another_nested_type_in_one_undo_step() {
        let (mut m, a, b) = setup();
        let ctype = m.component(a).unwrap().ctype;
        assert_eq!(m.nest_parts(a).unwrap()[0].target, "Leg:Round");
        assert!(m.nest_swap_choices(a, "L1").unwrap().contains(&("Leg:Square".into(), true)));
        m.swap_nested(a, "L1", Some("Leg:Square")).unwrap();
        assert!((vol(&m, a) - 0.06 * 0.06 * 0.7).abs() < 1e-12);
        assert!((vol(&m, b) - 0.04 * 0.04 * 0.7).abs() < 1e-12, "the other instance keeps its part");
        assert_eq!(m.component(a).unwrap().ctype, ctype, "the type stays");
        let p = &m.nest_parts(a).unwrap()[0];
        assert!(p.swapped && p.target == "Leg:Square");
        assert!(m.swap_nested(a, "L1", Some("Leg:Square")).is_err(), "no empty step");
        assert!(m.swap_nested(a, "L9", Some("Leg")).is_err());
        m.undo().unwrap();
        assert!((vol(&m, a) - 0.04 * 0.04 * 0.7).abs() < 1e-12);
        m.swap_nested(a, "L1", Some("Leg:Square")).unwrap();
        m.swap_nested(a, "L1", None).unwrap();
        assert!(!m.nest_parts(a).unwrap()[0].swapped);
    }

    #[test]
    fn a_project_family_is_embedded_and_survives_save_and_load() {
        let (mut m, a, b) = setup();
        m.load_family(KNOB).unwrap();
        assert!(m.nest_swap_choices(a, "L1").unwrap().contains(&("Knob".into(), false)));
        m.swap_nested(a, "L1", Some("Knob")).unwrap();
        assert!((vol(&m, a) - 0.001).abs() < 1e-12);
        assert!((vol(&m, b) - 0.04 * 0.04 * 0.7).abs() < 1e-12);
        let dir = std::env::temp_dir().join(format!("ddc_nest_swap_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("n.ddc");
        m.backup_to(&path).unwrap();
        let m2 = Model::open(path.to_str().unwrap()).unwrap();
        assert!((vol(&m2, a) - 0.001).abs() < 1e-12, "the swap is read back");
        assert!(m2.nest_parts(a).unwrap()[0].swapped);
        assert!(!m2.nest_parts(b).unwrap()[0].swapped);
        drop(m2);
        let _ = std::fs::remove_dir_all(&dir);
        m.undo().unwrap();
        assert!(m.family(m.family_id("NestTable").unwrap().unwrap()).unwrap().ext.child("Knob").is_none(), "embedding is undone with the swap");
    }
}
