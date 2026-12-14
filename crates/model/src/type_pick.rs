// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A type given by name: the one resolver of the hand command and the AI tool. A whole number
//! is an id; otherwise the name matches whole in any letter case, then as the start of exactly
//! one name. An unknown or ambiguous name is refused with the candidates.

use crate::{Error, Model};

/// One type to choose from: id, its name, and the longer label ("family: name") shown in errors.
pub struct Pick {
    pub id: i64,
    pub name: String,
    pub label: String,
}

const SHOWN: usize = 8;

fn list(v: &[&Pick]) -> String {
    let mut s: Vec<&str> = v.iter().take(SHOWN).map(|p| p.label.as_str()).collect();
    let more = v.len().saturating_sub(SHOWN);
    let tail = if more > 0 { format!(", +{more} more") } else { String::new() };
    s.dedup();
    format!("{}{tail}", s.join(", "))
}

/// The id of the type `want` names among `items`; `what` names the thing in errors.
pub fn pick_type(items: &[Pick], want: &str, what: &str) -> Result<i64, Error> {
    let w = want.trim().to_lowercase();
    if w.is_empty() {
        return Err(Error::Invalid(format!("{what}: the type name is empty")));
    }
    if let Ok(n) = w.parse::<i64>() {
        if items.iter().any(|p| p.id == n) {
            return Ok(n);
        }
    }
    let one = |hits: Vec<&Pick>, how: &str| -> Option<Result<i64, Error>> {
        match hits.as_slice() {
            [] => None,
            [p] => Some(Ok(p.id)),
            _ => Some(Err(Error::Invalid(format!(
                "{what}: the type {:?} is {how}: {}; give the full name",
                want.trim(),
                list(&hits)
            )))),
        }
    };
    let exact: Vec<&Pick> =
        items.iter().filter(|p| p.name.to_lowercase() == w || p.label.to_lowercase() == w).collect();
    if let Some(r) = one(exact, "ambiguous, it names several") {
        return r;
    }
    let start: Vec<&Pick> =
        items.iter().filter(|p| p.name.to_lowercase().starts_with(&w) || p.label.to_lowercase().starts_with(&w)).collect();
    if let Some(r) = one(start, "ambiguous, it starts several") {
        return r;
    }
    let all: Vec<&Pick> = items.iter().collect();
    Err(Error::Invalid(format!("{what}: no type {:?}; the choices are: {}", want.trim(), list(&all))))
}

impl Model {
    /// The type of `table:id`'s kind that `name` picks (see `pick_type`); doors and windows
    /// are listed with their family.
    pub fn resolve_elem_type(&self, table: &str, id: i64, name: &str) -> Result<i64, Error> {
        let what = format!("{table}:{id}");
        let items: Vec<Pick> = if table == "opening" {
            let kind: String =
                self.db.query_row("SELECT kind FROM opening WHERE id=?1", [id], |r| r.get(0))?;
            self.opening_types(&kind)?
                .into_iter()
                .map(|r| Pick { id: r.id, label: format!("{}: {}", r.family_name, r.name), name: r.name })
                .collect()
        } else {
            self.elem_type_options(table, id)?
                .into_iter()
                .map(|t| Pick { id: t.r.id, label: t.name.clone(), name: t.name })
                .collect()
        };
        let r = pick_type(&items, name, &what);
        if r.is_ok() {
            return r;
        }
        // the name of a loaded family of the same category: the type the family swap would take
        let comp = match table {
            "comp" => Some(id),
            "opening" => self.opening_component(id)?,
            _ => None,
        };
        if let Some(c) = comp {
            let want = name.trim();
            let hit = self.swap_family_choices(c)?.into_iter().find(|(n, loaded)| *loaded && n.eq_ignore_ascii_case(want));
            if let Some(fid) = hit.map(|h| self.family_id(&h.0)).transpose()?.flatten() {
                return self.swap_type_for(c, fid);
            }
        }
        r
    }
}
