// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Family parameters edited from the model, on a placed instance: its reference planes in world
//! space, dimension to parameter, values and formulas, "Show if" and the types table with a
//! clipboard paste. Each edit rewrites the stored definition through `FamDoc`, moves the stored
//! values the new definition needs (nothing in the model moves unless a value changes), and
//! rebuilds every type and instance in one undo step; embedding families follow (`reload_into`).

use std::collections::HashMap;

use ddc_geom::component::doc::{mm, FamDoc};
use ddc_geom::component::ext::Cons;
use ddc_geom::component::{name, Axis, Family, Kind, Resolved, Value};
use rusqlite::{params, OptionalExtension};

use crate::components::reload_into;
use crate::ops::Inv;
use crate::{Error, Model};

/// Positions closer than this are the same plane position, m.
const SAME: f64 = 1e-7;

fn invalid<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(m.into()))
}

fn fam_err(e: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("component: {e}"))
}

/// What fixes a reference plane.
#[derive(Clone, Debug, PartialEq)]
pub enum PlaneRule {
    /// Pinned to a number.
    Fixed,
    /// Pinned to a formula (its text).
    Formula(String),
    /// Free: the plane sketch places it.
    Free,
    /// Free and driven by a dimension tied to this parameter.
    Param(String),
}

/// A reference plane of one instance.
#[derive(Clone, Debug, PartialEq)]
pub struct CompPlane {
    pub name: String,
    pub axis: Axis,
    /// Position in definition coordinates, m.
    pub at: f64,
    pub rule: PlaneRule,
    /// World rectangle of the plane over the instance's body box (a little larger), in order.
    pub corners: [(f64, f64, f64); 4],
}

/// A type-parameter column of the types table.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeColumn {
    pub name: String,
    pub kind: Kind,
}

/// A type row: stored id, name and the value of every column (stored, else the default).
#[derive(Clone, Debug, PartialEq)]
pub struct TypeRow {
    pub id: i64,
    pub name: String,
    pub values: Vec<Value>,
}

/// Rows are types, columns are the type parameters that take a value (formulas excluded).
#[derive(Clone, Debug, PartialEq)]
pub struct TypesTable {
    pub columns: Vec<TypeColumn>,
    pub rows: Vec<TypeRow>,
}

/// Stored values of one family: types and instances, parsed by the current definition.
struct Stored {
    types: Vec<(i64, String, Vec<(String, Value)>)>,
    insts: Vec<(i64, i64, Vec<(String, Value)>)>,
}

impl Stored {
    fn type_vals(&self, ctype: i64) -> &[(String, Value)] {
        self.types
            .iter()
            .find(|t| t.0 == ctype)
            .map_or(&[], |t| t.2.as_slice())
    }
}

/// The new state an edit writes.
struct Plan {
    text: String,
    types: Vec<(i64, Vec<(String, Value)>)>,
    insts: Vec<(i64, Vec<(String, Value)>)>,
}

fn set_val(vals: &mut Vec<(String, Value)>, k: &str, v: Value) {
    vals.retain(|x| x.0 != k);
    vals.push((k.to_string(), v));
}

fn get_val<'a>(vals: &'a [(String, Value)], k: &str) -> Option<&'a Value> {
    vals.iter().find(|x| x.0 == k).map(|x| &x.1)
}

fn axis_of(f: &Family, plane: &str) -> Option<Axis> {
    f.refs
        .iter()
        .find(|r| r.name == plane)
        .map(|r| r.axis)
        .or_else(|| f.ext.free_refs.iter().find(|r| r.name == plane).map(|r| r.axis))
}

fn plane_names(f: &Family) -> Vec<&str> {
    f.refs
        .iter()
        .map(|r| r.name.as_str())
        .chain(f.ext.free_refs.iter().map(|r| r.name.as_str()))
        .collect()
}

/// Positions of every reference plane for one set of values.
fn positions(f: &Family, r: &Resolved) -> Vec<(String, f64)> {
    plane_names(f)
        .into_iter()
        .map(|n| (n.to_string(), r.num(n).unwrap_or(f64::NAN)))
        .collect()
}

fn plain_number(s: &str) -> bool {
    crate::parse_invariant(s).is_some()
}

/// Name and unit of a pasted header cell: `Width`, `Width (mm)`, `Width [mm]`, `Width, mm`.
fn header_cell(s: &str) -> (String, Option<String>) {
    let s = s.trim();
    for (open, close) in [('(', ')'), ('[', ']')] {
        if let Some(body) = s.strip_suffix(close) {
            if let Some(k) = body.rfind(open) {
                let unit = body[k + 1..].trim();
                if !unit.is_empty() {
                    return (body[..k].trim().to_string(), Some(unit.to_string()));
                }
            }
        }
    }
    if let Some((n, u)) = s.rsplit_once(',') {
        let u = u.trim();
        if !u.is_empty() && u.chars().all(|c| c.is_alphabetic() || c.is_ascii_digit()) {
            return (n.trim().to_string(), Some(u.to_string()));
        }
    }
    (s.to_string(), None)
}

/// One pasted cell as the definition text of a value of `kind`.
fn cell_text(kind: Kind, cell: &str, unit: Option<&str>) -> Result<String, String> {
    let c = cell.trim();
    if kind.is_text() {
        let t = c
            .strip_prefix('"')
            .and_then(|x| x.strip_suffix('"'))
            .unwrap_or(c);
        return Ok(format!("\"{}\"", t.replace('"', "'")));
    }
    if kind == Kind::Bool {
        match c.to_lowercase().as_str() {
            "yes" | "true" | "on" => return Ok("1".into()),
            "no" | "false" | "off" => return Ok("0".into()),
            _ => {}
        }
    }
    // a decimal comma, as spreadsheets in many locales copy it
    let c = if c.contains(',') && !c.contains('.') {
        c.replacen(',', ".", 1)
    } else {
        c.to_string()
    };
    let dimensionless = matches!(kind, Kind::Number | Kind::Int | Kind::Bool);
    if plain_number(&c) && !dimensionless {
        return match unit {
            Some(u) => Ok(format!("{c}{u}")),
            None => Err(format!(
                "{c} has no unit; write it with one (800mm) or put the unit in the column header (Width (mm))"
            )),
        };
    }
    Ok(c)
}

/// Reads a table copied from a spreadsheet (tab separated; `;` when the header has no tab):
/// the first row names the type parameters, the first column the types. An empty cell keeps the
/// type's current value (`current`), else the default. Unknown, instance and formula columns are
/// refused with the reason, never skipped.
pub fn parse_types_table(
    f: &Family,
    current: &[(String, Vec<(String, Value)>)],
    text: &str,
) -> Result<Vec<(String, Vec<(String, Value)>)>, String> {
    let mut lines = text
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty());
    let head = lines.next().ok_or("the pasted table is empty")?;
    let sep = if head.contains('\t') || !head.contains(';') {
        '\t'
    } else {
        ';'
    };
    let mut cols = vec![];
    for (k, h) in head.split(sep).enumerate().skip(1) {
        let (name, unit) = header_cell(h);
        if name.is_empty() {
            return Err(format!("column {}: the header cell is empty", k + 1));
        }
        let whole = f.param_shown(h.trim()).filter(|_| f.param(&name).is_none());
        let unit = if whole.is_some() { None } else { unit };
        let Some(p) = whole.or_else(|| f.param_shown(&name)) else {
            let known: Vec<&str> = f
                .params
                .iter()
                .filter(|p| !p.instance && p.formula.is_none() && !f.ext.has_text_formula(&p.name))
                .map(|p| f.label(&p.name))
                .collect();
            return Err(format!(
                "column {name}: {} has no such parameter; type parameters: {}",
                f.name,
                known.join(", ")
            ));
        };
        if p.instance {
            return Err(format!(
                "column {name}: an instance parameter; set it on the instances, not in the types table"
            ));
        }
        let name = p.name.clone();
        if p.formula.is_some() || f.ext.has_text_formula(&name) {
            return Err(format!("column {name}: a formula computes it, a value cannot be pasted"));
        }
        if cols.iter().any(|c: &(String, Kind, Option<String>)| c.0 == name) {
            return Err(format!("column {name} appears twice"));
        }
        cols.push((name, p.kind, unit));
    }
    let mut out: Vec<(String, Vec<(String, Value)>)> = vec![];
    for (n, line) in lines.enumerate() {
        let row = n + 2;
        let cells: Vec<&str> = line.split(sep).collect();
        let name = cells[0].trim().trim_matches('"').trim().to_string();
        if name.is_empty() {
            return Err(format!("row {row}: the type name is empty"));
        }
        if out.iter().any(|t| t.0 == name) {
            return Err(format!("row {row}: type {name} appears twice"));
        }
        if cells.len() > cols.len() + 1 && cells[cols.len() + 1..].iter().any(|c| !c.trim().is_empty()) {
            return Err(format!("row {row}: more cells than header columns"));
        }
        let mut vals = current
            .iter()
            .find(|t| t.0 == name)
            .map(|t| t.1.clone())
            .unwrap_or_default();
        for (k, (pname, kind, unit)) in cols.iter().enumerate() {
            let cell = cells.get(k + 1).map_or("", |c| c.trim());
            if cell.is_empty() {
                continue;
            }
            let t = cell_text(*kind, cell, unit.as_deref())
                .map_err(|e| format!("row {row}, {pname}: {e}"))?;
            let v = f
                .assignments(&format!("{pname}={t}"))
                .map_err(|e| format!("row {row}, {e}"))?
                .pop()
                .map(|x| x.1)
                .ok_or_else(|| format!("row {row}, {pname}: no value"))?;
            set_val(&mut vals, pname, v);
        }
        out.push((name, vals));
    }
    if out.is_empty() {
        return Err("the pasted table has a header but no type rows".into());
    }
    Ok(out)
}

impl Model {
    fn comp_family_of(&self, inst: i64) -> Result<i64, Error> {
        self.db
            .query_row(
                "SELECT t.family FROM comp c JOIN comp_type t ON t.id=c.ctype WHERE c.id=?1",
                [inst],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no such component {inst}")))
    }

    fn stored(&self, fid: i64, f: &Family) -> Result<Stored, Error> {
        let mut st = self
            .db
            .prepare("SELECT id, name, vals FROM comp_type WHERE family=?1 ORDER BY id")?;
        let rows: Vec<(i64, String, String)> = st
            .query_map([fid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let types = rows
            .into_iter()
            .map(|(id, n, v)| Ok((id, n, f.assignments(&v).map_err(fam_err)?)))
            .collect::<Result<_, Error>>()?;
        let mut st = self.db.prepare(
            "SELECT c.id, c.ctype, c.vals FROM comp c JOIN comp_type t ON t.id=c.ctype \
             WHERE t.family=?1 ORDER BY c.id",
        )?;
        let rows: Vec<(i64, i64, String)> = st
            .query_map([fid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let insts = rows
            .into_iter()
            .map(|(id, t, v)| Ok((id, t, f.assignments(&v).map_err(fam_err)?)))
            .collect::<Result<_, Error>>()?;
        Ok(Stored { types, insts })
    }

    /// Writes a plan in one operation: values first, then the definition, so the rebuild check of
    /// `reload_into` sees the values the new definition expects.
    fn apply_family_plan(&mut self, kind: &str, fid: i64, p: Plan) -> Result<(), Error> {
        let f = Family::parse(&p.text).map_err(fam_err)?;
        let types: Vec<(i64, String)> = p
            .types
            .iter()
            .map(|(id, v)| (*id, f.assignments_text(v)))
            .collect();
        let insts: Vec<(i64, String)> = p
            .insts
            .iter()
            .map(|(id, v)| (*id, f.assignments_text(v)))
            .collect();
        let comps = self.family_comps(fid)?;
        self.keep_joined(kind, &comps, |m| m.op(kind, |db| {
            let mut first = Inv::default().restore(db, "comp_type", "family", fid)?;
            for (id, vals) in &types {
                db.execute("UPDATE comp_type SET vals=?2 WHERE id=?1", params![id, vals])?;
            }
            for (id, vals) in &insts {
                first = first.restore(db, "comp", "id", *id)?;
                db.execute("UPDATE comp SET vals=?2 WHERE id=?1", params![id, vals])?;
            }
            let (inv, _) = reload_into(db, fid, &f, &p.text, false)?;
            // undo runs in order: the reload's snapshot holds the new values, ours the old ones
            Ok(((), fid, inv.then(first)))
        }))
    }

    /// Reference planes of an instance in world space, with what fixes each one.
    pub fn comp_planes(&self, inst: i64) -> Result<Vec<CompPlane>, Error> {
        let fid = self.comp_family_of(inst)?;
        let doc = FamDoc::new(self.family_def(fid)?);
        let (f, r, b) = self.component_built(inst, ddc_geom::component::Lod::Medium)?;
        let pl = self.component_quantities(inst)?.placement;
        let o = f.ext.origin_at(&r).map_err(fam_err)?;
        let o = [o.x, o.y, o.z];
        let (lo, hi) = (b.bbox[0], b.bbox[1]);
        let mut lo = [lo.x, lo.y, lo.z];
        let mut hi = [hi.x, hi.y, hi.z];
        for k in 0..3 {
            let pad = ((hi[k] - lo[k]) * 0.1).max(0.1);
            lo[k] -= pad;
            hi[k] += pad;
        }
        let mut out = vec![];
        for name in plane_names(&f) {
            let axis = axis_of(&f, name).unwrap_or(Axis::X);
            let at = r.num(name).unwrap_or(0.0);
            let rule = if let Some(p) = f.refs.iter().find(|x| x.name == name) {
                let mut v = vec![];
                p.at.vars(&mut v);
                if v.is_empty() {
                    PlaneRule::Fixed
                } else {
                    let text = doc
                        .find("ref", name)
                        .and_then(|s| s.text.split_once('=').map(|x| x.1.trim().to_string()))
                        .unwrap_or_default();
                    PlaneRule::Formula(text)
                }
            } else {
                f.ext
                    .cons
                    .iter()
                    .find(|c| matches!(c, Cons::Dim { .. }) && c.names().contains(&name))
                    .and_then(|c| c.param())
                    .map_or(PlaneRule::Free, |p| PlaneRule::Param(p.to_string()))
            };
            let (k, u, w) = match axis {
                Axis::X => (0, 1, 2),
                Axis::Y => (1, 0, 2),
                Axis::Z => (2, 0, 1),
            };
            let mut corners = [(0.0, 0.0, 0.0); 4];
            for (c, (su, sw)) in [(lo[u], lo[w]), (hi[u], lo[w]), (hi[u], hi[w]), (lo[u], hi[w])]
                .into_iter()
                .enumerate()
            {
                let mut p = [0.0; 3];
                p[k] = at - o[k];
                p[u] = su;
                p[w] = sw;
                corners[c] = pl.apply((p[0], p[1], p[2]));
            }
            out.push(CompPlane {
                name: name.to_string(),
                axis,
                at,
                rule,
                corners,
            });
        }
        Ok(out)
    }

    /// "Dimension to parameter" between two planes of an instance: a new length parameter `name`
    /// (type or instance) tied to `b − a`. Every stored type (or instance) gets its measured
    /// distance, so nothing moves; a plane pinned to a number is freed when the dimension needs it.
    pub fn comp_dim_to_param(
        &mut self,
        inst: i64,
        a: &str,
        b: &str,
        name: &str,
        instance: bool,
    ) -> Result<(), Error> {
        let fid = self.comp_family_of(inst)?;
        let def = self.family_def(fid)?;
        let f = Family::parse(&def).map_err(fam_err)?;
        let (id, label) = name::new_name(name).map_err(Error::Invalid)?;
        let (shown, name) = (name.trim(), id.as_str());
        if f.param_shown(shown).is_some() || f.param(name).is_some() || plane_names(&f).contains(&name) {
            return invalid(format!("{name} is already used in family {}", f.name));
        }
        let (ax, bx) = match (axis_of(&f, a), axis_of(&f, b)) {
            (Some(x), Some(y)) => (x, y),
            (None, _) => return invalid(format!("family {} has no reference plane {a}", f.name)),
            (_, None) => return invalid(format!("family {} has no reference plane {b}", f.name)),
        };
        if a == b || ax != bx {
            return invalid(format!(
                "a dimension joins two different parallel planes; {a} and {b} are not"
            ));
        }
        let s = self.stored(fid, &f)?;
        let ctype: i64 = self
            .db
            .query_row("SELECT ctype FROM comp WHERE id=?1", [inst], |r| r.get(0))?;
        let resolve = |tv: &[(String, Value)], iv: &[(String, Value)]| {
            f.resolve(tv, iv).map_err(fam_err)
        };
        let iv_of = |id: i64| s.insts.iter().find(|x| x.0 == id).map_or(&[][..], |x| x.2.as_slice());
        let r0 = resolve(s.type_vals(ctype), iv_of(inst))?;
        let d0 = r0.num(b).unwrap_or(0.0) - r0.num(a).unwrap_or(0.0);
        // the parameter reads as a positive size
        let (a, b, sign) = if d0 < 0.0 { (b, a, -1.0) } else { (a, b, 1.0) };
        let dist = |r: &Resolved| sign * (r.num(b).unwrap_or(0.0) - r.num(a).unwrap_or(0.0));
        let default = dist(&r0);
        if default.abs() < SAME {
            return invalid(format!("{a} and {b} coincide here; a dimension needs a distance"));
        }
        // measured values: per type, or per instance
        let mut type_d: HashMap<i64, f64> = HashMap::new();
        for (id, tname, tv) in &s.types {
            let d = dist(&resolve(tv, &[])?);
            if !instance {
                for (iid, t, iv) in &s.insts {
                    if *t == *id && (dist(&resolve(tv, iv)?) - d).abs() > SAME {
                        return invalid(format!(
                            "{a} to {b} differs between instances of type {tname} (instance {iid}); \
                             make {name} an instance parameter"
                        ));
                    }
                }
            }
            type_d.insert(*id, d);
        }
        let mut inst_d: HashMap<i64, f64> = HashMap::new();
        for (iid, t, iv) in &s.insts {
            inst_d.insert(*iid, dist(&resolve(s.type_vals(*t), iv)?));
        }
        let pinned_const = |p: &str| {
            f.refs.iter().find(|x| x.name == p).is_some_and(|x| {
                let mut v = vec![];
                x.at.vars(&mut v);
                v.is_empty()
            })
        };
        let is_free = |p: &str| f.ext.free_refs.iter().any(|x| x.name == p);
        let mut tries: Vec<Option<&str>> = vec![];
        if is_free(a) || is_free(b) {
            tries.push(None);
        }
        for p in [b, a] {
            if pinned_const(p) {
                tries.push(Some(p));
            }
        }
        if tries.is_empty() {
            return invalid(format!(
                "{a} and {b} both follow formulas; change those formulas, or free one plane first"
            ));
        }
        let mut why = String::new();
        for free in tries {
            match self.dim_plan(&f, &def, &s, (a, b, name, instance, default), free, (&type_d, &inst_d)) {
                Ok(mut p) => {
                    if let Some(t) = &label {
                        let mut doc = FamDoc::new(p.text);
                        doc.set_label(name, t).map_err(fam_err)?;
                        p.text = doc.text().to_string();
                    }
                    return self.apply_family_plan("comp_family_edit", fid, p);
                }
                Err(e) => why = e,
            }
        }
        invalid(format!("dimension {a} to {b} cannot become {shown}: {why}"))
    }

    /// One way to add the dimension (`free` names a plane to unpin first); `Err` says why not.
    #[allow(clippy::type_complexity)]
    fn dim_plan(
        &self,
        f: &Family,
        def: &str,
        s: &Stored,
        (a, b, name, instance, default): (&str, &str, &str, bool, f64),
        free: Option<&str>,
        (type_d, inst_d): (&HashMap<i64, f64>, &HashMap<i64, f64>),
    ) -> Result<Plan, String> {
        let e = |x: ddc_geom::component::FamilyError| x.to_string();
        let mut doc = FamDoc::new(def.to_string());
        if let Some(p) = free {
            let at = f.refs.iter().find(|x| x.name == p).map_or(0.0, |x| {
                x.at.eval(&|_| None).map(|q| q.v).unwrap_or(0.0)
            });
            doc.set_ref_free(p, true, at).map_err(e)?;
        }
        doc.add_param(name, Kind::Length, instance, &mm(default)).map_err(e)?;
        doc.add_dim(name, a, b).map_err(e)?;
        if !instance {
            let mut text_types = f.types.clone();
            for t in &mut text_types {
                let r = f.resolve(&t.values, &[]).map_err(e)?;
                let d = r.num(b).unwrap_or(0.0) - r.num(a).unwrap_or(0.0);
                set_val(&mut t.values, name, Value::Num(d));
            }
            if !text_types.is_empty() {
                let nf = Family::parse(doc.text()).map_err(e)?;
                doc.set_types(&nf, &text_types).map_err(e)?;
            }
        }
        let nf = Family::parse(doc.text()).map_err(e)?;
        let dim_ix = nf.ext.cons.len() - 1;
        let mut plan = Plan {
            text: doc.text().to_string(),
            types: vec![],
            insts: vec![],
        };
        for (id, _, tv) in &s.types {
            let mut v = tv.clone();
            if !instance {
                set_val(&mut v, name, Value::Num(type_d[id]));
            }
            plan.types.push((*id, v));
        }
        for (iid, _, iv) in &s.insts {
            let mut v = iv.clone();
            if instance {
                set_val(&mut v, name, Value::Num(inst_d[iid]));
            }
            plan.insts.push((*iid, v));
        }
        // nothing moves, and the new dimension is not already implied by the others
        let check = |otv: &[(String, Value)], oiv: &[(String, Value)], ntv: &[(String, Value)], niv: &[(String, Value)]| -> Result<(), String> {
            let before = positions(f, &f.resolve(otv, oiv).map_err(e)?);
            let nr = nf.resolve(ntv, niv).map_err(e)?;
            for (p, v) in before {
                let w = nr.num(&p).unwrap_or(f64::NAN);
                if (w - v).abs() > SAME {
                    return Err(format!("plane {p} would move from {} to {}", mm(v), mm(w)));
                }
            }
            let rep = nf.rig_report(&nr).map_err(e)?;
            if rep.redundant_ids.contains(&dim_ix) {
                return Err(format!("the other constraints already fix the distance from {a} to {b}"));
            }
            Ok(())
        };
        // an instance parameter takes its default on a bare type: only placed instances must stay
        if !instance {
            for ((_, _, otv), (_, ntv)) in s.types.iter().zip(&plan.types) {
                check(otv, &[], ntv, &[])?;
            }
        }
        for ((_, t, oiv), (_, niv)) in s.insts.iter().zip(&plan.insts) {
            let k = s.types.iter().position(|x| x.0 == *t).unwrap_or(0);
            let (otv, ntv) = (s.type_vals(*t), plan.types.get(k).map_or(&[][..], |x| x.1.as_slice()));
            check(otv, oiv, ntv, niv)?;
        }
        Ok(plan)
    }

    /// Value or formula of a family parameter (`tail`: `600mm`, `"Oak"`, `= Width / 2 - 50mm`),
    /// and its scope; a new name adds the parameter. A formula takes over the stored values of
    /// the parameter; a scope change moves them between types and instances, so nothing moves.
    pub fn family_set_param(
        &mut self,
        fid: i64,
        name: &str,
        kind: Kind,
        instance: bool,
        tail: &str,
    ) -> Result<(), Error> {
        let def = self.family_def(fid)?;
        let f = Family::parse(&def).map_err(fam_err)?;
        let shown = name.trim();
        let id = match f.param_shown(shown) {
            Some(p) => p.name.clone(),
            None => name::new_name(shown).map_err(Error::Invalid)?.0,
        };
        let name = id.as_str();
        let tail = tail.trim();
        if tail.is_empty() {
            return invalid(format!("{name}: give a value or a formula (= …)"));
        }
        let mut doc = FamDoc::new(def.clone());
        let old = f.param(name).cloned();
        // `type` lines of the text may only set type parameters that take a value
        let leaves_types = tail.starts_with('=') || instance;
        if old.is_some() && leaves_types && f.types.iter().any(|t| get_val(&t.values, name).is_some()) {
            let mut tt = f.types.clone();
            for t in &mut tt {
                t.values.retain(|x| x.0 != name);
            }
            doc.set_types(&f, &tt).map_err(fam_err)?;
        }
        match &old {
            Some(p) if p.kind != kind => {
                return invalid(format!(
                    "{name} is a {} parameter; to change the kind, add a new parameter",
                    p.kind.name()
                ))
            }
            Some(_) => doc.set_param(name, kind, instance, tail).map_err(fam_err)?,
            None => doc.add_param(shown, kind, instance, tail).map_err(fam_err)?,
        }
        let nf = Family::parse(doc.text()).map_err(fam_err)?;
        let s = self.stored(fid, &f)?;
        let settable =
            |x: &Family| x.param(name).is_some_and(|p| p.formula.is_none()) && !x.ext.has_text_formula(name);
        let mut plan = Plan {
            text: doc.text().to_string(),
            types: s.types.iter().map(|t| (t.0, t.2.clone())).collect(),
            insts: s.insts.iter().map(|t| (t.0, t.2.clone())).collect(),
        };
        if !settable(&nf) {
            for v in plan.types.iter_mut().map(|x| &mut x.1).chain(plan.insts.iter_mut().map(|x| &mut x.1)) {
                v.retain(|x| x.0 != name);
            }
        } else if let Some(p) = old.filter(|_| settable(&f)) {
            if !p.instance && instance {
                // type value moves onto every instance of the type
                for (k, (_, t, _)) in s.insts.iter().enumerate() {
                    let v = get_val(s.type_vals(*t), name).cloned().unwrap_or(p.default.clone());
                    if get_val(&plan.insts[k].1, name).is_none() {
                        set_val(&mut plan.insts[k].1, name, v);
                    }
                }
                for t in &mut plan.types {
                    t.1.retain(|x| x.0 != name);
                }
            } else if p.instance && !instance {
                for (k, (tid, tname, _)) in s.types.iter().enumerate() {
                    let mut seen: Option<Value> = None;
                    for (_, _, iv) in s.insts.iter().filter(|x| x.1 == *tid) {
                        let v = get_val(iv, name).cloned().unwrap_or(p.default.clone());
                        match &seen {
                            Some(w) if *w != v => {
                                return invalid(format!(
                                    "instances of type {tname} have different {name}; \
                                     make them equal first, or keep it an instance parameter"
                                ))
                            }
                            _ => seen = Some(v),
                        }
                    }
                    if let Some(v) = seen {
                        set_val(&mut plan.types[k].1, name, v);
                    }
                }
                for t in &mut plan.insts {
                    t.1.retain(|x| x.0 != name);
                }
            }
        }
        self.apply_family_plan("comp_family_edit", fid, plan)
    }

    /// Name people read for a parameter, plane, body or connector (`id` by either of its names);
    /// formulas and stored values keep the identifier. An empty text takes the label away.
    pub fn family_set_label(&mut self, fid: i64, id: &str, text: &str) -> Result<(), Error> {
        let def = self.family_def(fid)?;
        let f = Family::parse(&def).map_err(fam_err)?;
        let known = |n: &str| f.item_names().any(|x| x == n);
        let id = match f.id_of(id).filter(|n| !known(id) && known(n)) {
            Some(n) => n,
            None if known(id) => id.to_string(),
            None => return invalid(format!("family {} has no {id}", f.name)),
        };
        let mut doc = FamDoc::new(def);
        doc.set_label(&id, text).map_err(fam_err)?;
        let s = self.stored(fid, &f)?;
        let plan = Plan {
            text: doc.text().to_string(),
            types: s.types.into_iter().map(|t| (t.0, t.2)).collect(),
            insts: s.insts.into_iter().map(|t| (t.0, t.2)).collect(),
        };
        self.apply_family_plan("comp_family_edit", fid, plan)
    }

    /// "Show if": the solid or nested family `target` shows only while `cond` holds
    /// (`Width > 1200mm`); `None` shows it always.
    pub fn family_set_visible(&mut self, fid: i64, target: &str, cond: Option<&str>) -> Result<(), Error> {
        let def = self.family_def(fid)?;
        let f = Family::parse(&def).map_err(fam_err)?;
        let target = target.trim();
        if !f.solids.iter().any(|s| s.name == target) && !f.ext.nests.iter().any(|n| n.name == target) {
            return invalid(format!("family {} has no body or nested family {target}", f.name));
        }
        let cond = cond.map(str::trim).filter(|c| !c.is_empty());
        let mut doc = FamDoc::new(def);
        doc.set_visible(target, cond).map_err(fam_err)?;
        let s = self.stored(fid, &f)?;
        let plan = Plan {
            text: doc.text().to_string(),
            types: s.types.into_iter().map(|t| (t.0, t.2)).collect(),
            insts: s.insts.into_iter().map(|t| (t.0, t.2)).collect(),
        };
        self.apply_family_plan("comp_family_edit", fid, plan)
    }

    /// The types table of a family: type parameters that take a value, one row per stored type.
    pub fn family_types_table(&self, fid: i64) -> Result<TypesTable, Error> {
        let f = Family::parse(&self.family_def(fid)?).map_err(fam_err)?;
        let columns: Vec<TypeColumn> = f
            .params
            .iter()
            .filter(|p| !p.instance && p.formula.is_none() && !f.ext.has_text_formula(&p.name))
            .map(|p| TypeColumn {
                name: p.name.clone(),
                kind: p.kind,
            })
            .collect();
        let s = self.stored(fid, &f)?;
        let rows = s
            .types
            .into_iter()
            .map(|(id, name, tv)| TypeRow {
                id,
                name,
                values: columns
                    .iter()
                    .map(|c| {
                        get_val(&tv, &c.name)
                            .cloned()
                            .or_else(|| f.param(&c.name).map(|p| p.default.clone()))
                            .unwrap_or(Value::Num(0.0))
                    })
                    .collect(),
            })
            .collect();
        Ok(TypesTable { columns, rows })
    }

    /// Pastes a table copied from a spreadsheet into the family types (`parse_types_table`):
    /// named types are changed, new names added, in one undo step. Returns the rows written.
    pub fn family_paste_types(&mut self, fid: i64, text: &str) -> Result<usize, Error> {
        let f = Family::parse(&self.family_def(fid)?).map_err(fam_err)?;
        let s = self.stored(fid, &f)?;
        let current: Vec<(String, Vec<(String, Value)>)> =
            s.types.into_iter().map(|t| (t.1, t.2)).collect();
        let rows = parse_types_table(&f, &current, text).map_err(Error::Invalid)?;
        let n = rows.len();
        self.set_comp_types(fid, &rows)?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_cells_carry_units() {
        assert_eq!(header_cell("Width (mm)"), ("Width".into(), Some("mm".into())));
        assert_eq!(header_cell(" Depth [cm] "), ("Depth".into(), Some("cm".into())));
        assert_eq!(header_cell("Height, mm"), ("Height".into(), Some("mm".into())));
        assert_eq!(header_cell("Count"), ("Count".into(), None));
    }

    #[test]
    fn cells_take_decimal_commas_and_refuse_bare_lengths() {
        assert_eq!(cell_text(Kind::Length, "1,5", Some("m")).unwrap(), "1.5m");
        assert_eq!(cell_text(Kind::Length, "800mm", None).unwrap(), "800mm");
        assert_eq!(cell_text(Kind::Int, "4", None).unwrap(), "4");
        assert_eq!(cell_text(Kind::Bool, "yes", None).unwrap(), "1");
        assert_eq!(cell_text(Kind::Text, "Oak", None).unwrap(), "\"Oak\"");
        let e = cell_text(Kind::Length, "800", None).unwrap_err();
        assert!(e.contains("no unit") && e.contains("(mm)"), "{e}");
    }
}
