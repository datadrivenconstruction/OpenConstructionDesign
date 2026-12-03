// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Changing one size of a family part from an instance, the same for the person and the
//! assistant. Two questions come back as errors when the caller did not answer them:
//! `Error::SharedType` (the family has other instances: all of them, or only this one as a new
//! type) and `Error::DrivenPart` (the size comes from a parameter formula: keep the formula and
//! change the parameter, or replace the formula with a number). Every change is one undo step.

use ddc_geom::component::doc::{mm, FamDoc};
use ddc_geom::component::expr::{self, Q};
use ddc_geom::component::{Family, Lod, Resolved, Value};

use crate::family_capture::fam_err;
use crate::{Error, Model};

/// One size of a part: argument `arg` (0-based) of clause `clause` of solid `solid`, for
/// example `Board`, `rect`, 2 for the width of `extrude Board rect(0, 0, Width, 600mm)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartDim {
    pub solid: String,
    pub clause: String,
    pub arg: usize,
}

/// Which instances a part change reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PartScope {
    /// Refuses with `Error::SharedType` or `Error::SharedParam` when others would change.
    Ask,
    /// Every instance of the family.
    All,
    /// The current type only; for a change of a type parameter.
    ThisType,
    /// Only this instance: it moves to a new type with this name.
    ThisAsNewType(String),
}

/// What happens to a size computed from parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Driven {
    /// Refuses with `Error::DrivenPart`.
    Ask,
    /// The formula stays; the parameter it reads takes the value that gives the size.
    ChangeParam,
    /// The formula is replaced with the number.
    FixNumber,
}

/// A size as it stands: its text, the parameters it reads and its value here (m).
#[derive(Clone, Debug, PartialEq)]
pub struct PartDimInfo {
    pub text: String,
    pub params: Vec<String>,
    pub value: f64,
}

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

impl std::fmt::Display for PartDim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}[{}]", self.solid, self.clause, self.arg)
    }
}

/// The size written as `text`, resolved with the values of one instance.
fn dim_info(f: &Family, r: &Resolved, text: String) -> Result<PartDimInfo, Error> {
    let e = expr::parse(&text).map_err(|e| Error::Invalid(format!("family: {e}")))?;
    let mut vars = vec![];
    e.vars(&mut vars);
    let params: Vec<String> = vars.into_iter().filter(|v| f.param(v).is_some()).collect();
    let value = e.eval(&|n| r.nums.get(n).copied()).map_err(Error::Invalid)?.v;
    Ok(PartDimInfo { text, params, value })
}

/// Ids of the instances of family `fam`.
fn family_instances(m: &Model, fam: i64) -> Result<Vec<i64>, Error> {
    let mut st = m.db.prepare(
        "SELECT id FROM comp WHERE ctype IN (SELECT id FROM comp_type WHERE family=?1) ORDER BY id",
    )?;
    let v = st.query_map([fam], |r| r.get::<_, i64>(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

/// Family text renamed, without the identity of the source family.
fn renamed(def: &str, name: &str) -> Result<String, Error> {
    let mut d = FamDoc::new(def);
    for s in d.stmts().into_iter().rev().filter(|s| s.head == "uid") {
        d.remove_stmt(&s).map_err(fam_err)?;
    }
    let head = d.stmts().into_iter().find(|s| s.head == "family");
    let Some(head) = head else { return invalid("family: the text has no family line") };
    d.replace_stmt(&head, &format!("family \"{}\"", name.replace('"', "'"))).map_err(fam_err)?;
    Ok(d.text().to_string())
}

impl Model {
    fn part_family(&self, inst: i64) -> Result<(i64, Family, String), Error> {
        let spec = self.component(inst)?;
        let fid: i64 = self.db.query_row("SELECT family FROM comp_type WHERE id=?1", [spec.ctype], |r| {
            r.get(0)
        })?;
        Ok((fid, self.family(fid)?, self.family_def(fid)?))
    }

    /// The size `dim` of the family of instance `inst`.
    pub fn family_part_dim(&self, inst: i64, dim: &PartDim) -> Result<PartDimInfo, Error> {
        let (_, f, def) = self.part_family(inst)?;
        let (_, r, _) = self.component_built(inst, Lod::Coarse)?;
        let text = FamDoc::new(def).solid_arg(&dim.solid, &dim.clause, dim.arg).map_err(fam_err)?;
        dim_info(&f, &r, text)
    }

    /// The sizes of the parts of the family of `inst` that a person edits as numbers: the
    /// arguments of the `rect`, `circle` and `z` clauses of every solid.
    pub fn family_part_dims(&self, inst: i64) -> Result<Vec<(PartDim, PartDimInfo)>, Error> {
        let (_, f, def) = self.part_family(inst)?;
        let (_, r, _) = self.component_built(inst, Lod::Coarse)?;
        let doc = FamDoc::new(def);
        let mut out = vec![];
        for st in doc.stmts() {
            if !matches!(st.head.as_str(), "extrude" | "revolve" | "sweep" | "blend") {
                continue;
            }
            for clause in ["rect", "circle", "z"] {
                for arg in 0.. {
                    let Ok(text) = doc.solid_arg(&st.name, clause, arg) else { break };
                    let dim = PartDim { solid: st.name.clone(), clause: clause.into(), arg };
                    if let Ok(info) = dim_info(&f, &r, text) {
                        out.push((dim, info));
                    }
                }
            }
        }
        Ok(out)
    }

    /// Instances a change of `dim` reaches when it goes to every instance.
    pub fn family_part_users(&self, inst: i64) -> Result<usize, Error> {
        let (fid, _, _) = self.part_family(inst)?;
        Ok(family_instances(self, fid)?.len())
    }

    /// The question that is still open for this change, as its error.
    pub fn family_part_question(
        &self,
        inst: i64,
        dim: &PartDim,
        scope: &PartScope,
        driven: Driven,
    ) -> Result<(), Error> {
        let info = self.family_part_dim(inst, dim)?;
        let (fid, f, _) = self.part_family(inst)?;
        let users = family_instances(self, fid)?.len();
        let driven = if info.params.is_empty() { Driven::FixNumber } else { driven };
        if self.op_top().is_ok() {
            return Ok(());
        }
        if driven == Driven::Ask {
            return Err(Error::DrivenPart {
                part: dim.solid.clone(),
                params: info.params,
                formula: info.text,
            });
        }
        let by_type = match (driven, info.params.as_slice()) {
            (Driven::ChangeParam, [p]) => f.param(p).filter(|p| !p.instance),
            _ => None,
        };
        if *scope == PartScope::ThisType && by_type.is_none() {
            return invalid("family: only a change of a type parameter can go to the current type alone");
        }
        if *scope != PartScope::Ask {
            return Ok(());
        }
        if let Some(p) = by_type {
            let types: Vec<String> = self.comp_types(fid)?.into_iter().map(|t| t.1).collect();
            if users > 1 || types.len() > 1 {
                return Err(Error::SharedParam { param: p.name.clone(), types, users });
            }
        } else if users > 1 {
            return Err(Error::SharedType { name: f.name, users });
        }
        Ok(())
    }

    /// Sets size `dim` of the family of `inst` to `value` (m), in one undo step. Returns the
    /// instance (it keeps its id; with `ThisAsNewType` it moves to the new type).
    pub fn family_part_set(
        &mut self,
        inst: i64,
        dim: &PartDim,
        value: f64,
        scope: &PartScope,
        driven: Driven,
    ) -> Result<i64, Error> {
        if !value.is_finite() {
            return invalid("family: the size must be a number");
        }
        self.family_part_question(inst, dim, scope, driven)?;
        let info = self.family_part_dim(inst, dim)?;
        let (fid, _, def) = self.part_family(inst)?;
        let driven = if info.params.is_empty() { Driven::FixNumber } else { driven };
        if driven == Driven::ChangeParam {
            return self.part_by_param(inst, dim, &info, value, scope);
        }
        let mut d = FamDoc::new(def.clone());
        d.set_solid_arg(&dim.solid, &dim.clause, dim.arg, &mm(value)).map_err(fam_err)?;
        let text = d.text().to_string();
        match scope {
            PartScope::ThisAsNewType(name) => self.compound("family_part_new_type", |m| {
                m.part_to_new_family(inst, &text, name)?;
                Ok(inst)
            }),
            _ => self.compound("family_part_edit", |m| {
                m.reload_family(fid, &text)?;
                Ok(inst)
            }),
        }
    }

    /// The family copied under `name` with `text`; the instance moves to the type of the same
    /// name in the copy, with the values its old type had.
    pub(crate) fn part_to_new_family(&mut self, inst: i64, text: &str, name: &str) -> Result<(), Error> {
        let name = name.trim();
        if name.is_empty() {
            return invalid("family: the new type needs a name");
        }
        let mut spec = self.component(inst)?;
        let old_type: String =
            self.db.query_row("SELECT name FROM comp_type WHERE id=?1", [spec.ctype], |r| r.get(0))?;
        let vals = self.comp_type_values(spec.ctype)?;
        let nf = self.load_family(&renamed(text, name)?)?;
        let types = self.comp_types(nf)?;
        let t = types
            .iter()
            .find(|t| t.1 == old_type)
            .or_else(|| types.first())
            .map(|t| t.0)
            .ok_or_else(|| Error::Invalid("family: the copy has no type".into()))?;
        self.set_comp_type_values(t, &vals)?;
        spec.ctype = t;
        self.update_component(inst, &spec)
    }

    /// Keeps the formula: the one parameter it reads takes the value that gives `value`.
    fn part_by_param(
        &mut self,
        inst: i64,
        dim: &PartDim,
        info: &PartDimInfo,
        value: f64,
        scope: &PartScope,
    ) -> Result<i64, Error> {
        let [pname] = info.params.as_slice() else {
            return invalid(format!(
                "family: {} reads {}; change one of them or replace the formula with a number",
                dim.solid,
                info.params.join(", ")
            ));
        };
        let (fid, f, _) = self.part_family(inst)?;
        let p = f.param(pname).expect("a parameter of the family").clone();
        if p.formula.is_some() {
            return invalid(format!("family: {pname} is computed by a formula; replace the size with a number"));
        }
        let e = expr::parse(&info.text).map_err(|e| Error::Invalid(format!("family: {e}")))?;
        let (_, r, _) = self.component_built(inst, Lod::Coarse)?;
        let p0 = *r.nums.get(pname).ok_or_else(|| Error::Invalid(format!("family: {pname} is not a number")))?;
        let at = |x: f64| {
            e.eval(&|n| if n == pname.as_str() { Some(Q { v: x, d: p0.d }) } else { r.nums.get(n).copied() })
                .map(|q| q.v)
                .map_err(Error::Invalid)
        };
        // the size is solved along the parameter: exact for the usual linear formulas
        let (mut x, mut y) = (p0.v, at(p0.v)?);
        for _ in 0..8 {
            if (y - value).abs() < 1e-9 {
                break;
            }
            let h = 1e-4_f64.max(x.abs() * 1e-6);
            let slope = (at(x + h)? - y) / h;
            if !slope.is_finite() || slope.abs() < 1e-12 {
                return invalid(format!("family: the size does not follow {pname}; replace it with a number"));
            }
            x -= (y - value) / slope;
            y = at(x)?;
        }
        if (y - value).abs() > 1e-6 {
            return invalid(format!("family: no value of {pname} gives this size; replace it with a number"));
        }
        let v = Value::Num(x);
        let put = |vals: &mut Vec<(String, Value)>| match vals.iter_mut().find(|t| t.0 == *pname) {
            Some(t) => t.1 = v.clone(),
            None => vals.push((pname.clone(), v.clone())),
        };
        self.compound("family_part_param", |m| {
            if p.instance {
                let all = match scope {
                    PartScope::All => family_instances(m, fid)?,
                    _ => vec![inst],
                };
                for c in all {
                    let mut s = m.component(c)?;
                    put(&mut s.values);
                    m.update_component(c, &s)?;
                }
                return Ok(inst);
            }
            let ctypes: Vec<i64> = match scope {
                PartScope::ThisAsNewType(name) => {
                    let t = m.elem_type_ref("comp", inst)?.expect("a component has a type");
                    let new = m.duplicate_type_ref(t, name.trim())?;
                    m.set_instances_type("comp", &[inst], new)?;
                    vec![new.id]
                }
                PartScope::ThisType => vec![m.component(inst)?.ctype],
                _ => m.comp_types(fid)?.into_iter().map(|t| t.0).collect(),
            };
            for t in ctypes {
                let mut vals = m.comp_type_values(t)?;
                put(&mut vals);
                m.set_comp_type_values(t, &vals)?;
            }
            Ok(inst)
        })
    }
}

#[cfg(test)]
#[path = "family_part_tests.rs"]
mod tests;
