// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Replace the family of placed components, not only their size: a door becomes a door of
//! another family (its nested parts with it), a chair another chair. Host, position, rotation
//! and mirror stay; the type is the one of the new family with the same name, else the nearest
//! size (doors and windows), else its first type. Instance values the new family does not know
//! are dropped. All instances change in one undo step.

use std::sync::OnceLock;

use ddc_geom::component::{Category, Hosting};
use rusqlite::OptionalExtension;

use crate::components::{checked, library, type_of, write};
use crate::opening_comp::type_sizes;
use crate::{Error, Model};

impl Model {
    /// Puts components `comps` (door and window fills included) on family `family`; one undo
    /// step. Returns how many changed (an instance already of that family is left as it is).
    pub fn swap_family(&mut self, comps: &[i64], family: i64) -> Result<usize, Error> {
        if comps.is_empty() {
            return Err(Error::Invalid("no components to swap".into()));
        }
        let types = self.comp_types(family)?;
        if types.is_empty() {
            return Err(Error::Invalid(format!("family {family} has no types")));
        }
        let mut plan: Vec<(i64, Option<i64>, i64)> = vec![];
        for &c in comps {
            let s = self.component(c)?;
            let (old_family, _, _) = type_of(&self.db, s.ctype)?;
            if old_family == family {
                continue;
            }
            let opening: Option<i64> = self
                .db
                .query_row("SELECT opening FROM opening_comp WHERE comp=?1", [c], |r| r.get(0))
                .optional()?;
            let t = self.pick_swap_type(&types, s.ctype, opening.is_some())?;
            plan.push((c, opening, t));
        }
        if plan.is_empty() {
            return Ok(0);
        }
        let n = plan.len();
        let run = |m: &mut Model| -> Result<(), Error> {
            for (c, opening, t) in &plan {
                match opening {
                    Some(o) => {
                        // instance values the new family has no parameter for go first
                        m.keep_values_of(*c, *t)?;
                        m.set_opening_component_type(*o, *t)?
                    }
                    None => m.swap_one(*c, *t)?,
                }
            }
            Ok(())
        };
        // inside a plan's transaction the plan is the one step
        if self.db.is_autocommit() {
            self.atomic("comp_family_swap", run)?;
        } else {
            run(self)?;
        }
        Ok(n)
    }

    /// Type of family `family` that component `comp` would take in [`Model::swap_family`].
    pub fn swap_type_for(&self, comp: i64, family: i64) -> Result<i64, Error> {
        let types = self.comp_types(family)?;
        if types.is_empty() {
            return Err(Error::Invalid(format!("family {family} has no types")));
        }
        let opening: Option<i64> =
            self.db.query_row("SELECT opening FROM opening_comp WHERE comp=?1", [comp], |r| r.get(0)).optional()?;
        self.pick_swap_type(&types, self.component(comp)?.ctype, opening.is_some())
    }

    /// Component `comp` (not a door or window fill) on type `t` of another family, kept in place.
    pub fn swap_comp_to_type(&mut self, comp: i64, t: i64) -> Result<(), Error> {
        if self.db.is_autocommit() {
            self.atomic("comp_family_swap", |m| m.swap_one(comp, t))
        } else {
            self.swap_one(comp, t)
        }
    }

    /// Families component `comp` can swap to: same category and hosting, the loaded ones first
    /// (`true`), then library families not loaded yet. Its own family is left out.
    pub fn swap_family_choices(&self, comp: i64) -> Result<Vec<(String, bool)>, Error> {
        let (own, f, _) = type_of(&self.db, self.component(comp)?.ctype)?;
        let fits = |c: Category, h: Hosting| c == f.category && h == f.hosting;
        let mut out: Vec<(String, bool)> = vec![];
        for (id, name) in self.families()? {
            if id != own && self.family(id).is_ok_and(|g| fits(g.category, g.hosting)) {
                out.push((name, true));
            }
        }
        for (name, c, h) in library_index() {
            if fits(*c, *h) && name != &f.name && !out.iter().any(|o| o.0 == *name) {
                out.push((name.clone(), false));
            }
        }
        Ok(out)
    }

    /// Type of `types` (the new family) for an instance of type `old`.
    fn pick_swap_type(&self, types: &[(i64, String)], old: i64, fills_opening: bool) -> Result<i64, Error> {
        let name: String = self.db.query_row("SELECT name FROM comp_type WHERE id=?1", [old], |r| r.get(0))?;
        let sized = |t: i64| type_sizes(&self.db, t).ok();
        let fit: Vec<(i64, &str, f64, f64)> = if fills_opening {
            types
                .iter()
                .filter_map(|(t, _)| sized(*t).map(|(_, k, w, h, _)| (*t, k, w, h)))
                .collect()
        } else {
            vec![]
        };
        if fills_opening && fit.is_empty() {
            return Err(Error::Invalid("the family has no door or window type for a wall opening".into()));
        }
        let ok = |t: i64| !fills_opening || fit.iter().any(|f| f.0 == t);
        if let Some((t, _)) = types.iter().find(|(t, n)| n.eq_ignore_ascii_case(&name) && ok(*t)) {
            return Ok(*t);
        }
        if let (true, Some((_, kind, w, h, _))) = (fills_opening, sized(old)) {
            let d = |f: &(i64, &str, f64, f64)| (f.1 != kind) as u8 as f64 * 1e6 + (f.2 - w).abs() + (f.3 - h).abs();
            if let Some(f) = fit.iter().min_by(|a, b| d(a).total_cmp(&d(b))) {
                return Ok(f.0);
            }
        }
        Ok(if fills_opening { fit[0].0 } else { types[0].0 })
    }

    /// One component on type `t` of another family, kept where it is.
    fn swap_one(&mut self, c: i64, t: i64) -> Result<(), Error> {
        let mut s = self.component(c)?;
        s.ctype = t;
        let (_, f, _) = type_of(&self.db, t)?;
        s.values.retain(|(k, _)| f.params.iter().any(|p| p.instance && p.name == *k));
        let (level, vals) = checked(&self.db, &s)?;
        self.keep_joined("comp_family_swap", &[c], |m| m.op("comp_family_swap", |db| {
            let inv = crate::ops::Inv::default().restore(db, "comp", "id", c)?;
            write(db, &s, level, &vals, Some(c))?;
            Ok(((), c, inv))
        }))
    }

    /// Drops instance values of `c` that type `t`'s family has no instance parameter for.
    fn keep_values_of(&mut self, c: i64, t: i64) -> Result<(), Error> {
        let mut s = self.component(c)?;
        let (_, f, _) = type_of(&self.db, t)?;
        let n = s.values.len();
        s.values.retain(|(k, _)| f.params.iter().any(|p| p.instance && p.name == *k));
        if s.values.len() == n {
            return Ok(());
        }
        self.mep_update_device(c, &s)
    }
}

/// (name, category, hosting) of every library family, parsed once.
fn library_index() -> &'static [(String, Category, Hosting)] {
    static IX: OnceLock<Vec<(String, Category, Hosting)>> = OnceLock::new();
    IX.get_or_init(|| {
        library().unwrap_or_default().into_iter().map(|f| (f.name, f.category, f.hosting)).collect()
    })
}

#[cfg(test)]
#[path = "family_swap_tests.rs"]
mod tests;
