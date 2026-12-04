// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Element keys for the revision link: the one string that names an element across exports.
//! Precedence: key written by the generator, then the key of the script that made it
//! (`group/name#n`), then the imported GlobalId, then a key minted once and kept.

use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension};

use crate::{Error, Model};

/// Property key of the key a generator wrote.
pub const KEY_PROP: &str = "DDC_Identity.ElementKey";
/// Property key of the key minted for an element that had none.
pub const MINTED_PROP: &str = "DDC_Identity.MintedKey";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySource {
    Generator,
    Script,
    Imported,
    Minted,
}

impl Model {
    /// The key of element `id` of table `kind` and where it came from; `None` when the element
    /// has no key yet (see [`Model::ensure_element_key`]).
    pub fn element_key(&self, kind: &str, id: i64) -> Result<Option<(String, KeySource)>, Error> {
        let prop = |key: &str| -> Result<Option<String>, Error> {
            Ok(self
                .sql()
                .query_row(
                    "SELECT CAST(value AS TEXT) FROM prop WHERE kind=?1 AND ref=?2 AND key=?3",
                    params![kind, id, key],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten()
                .filter(|s| !s.is_empty()))
        };
        if let Some(k) = prop(KEY_PROP)? {
            return Ok(Some((k, KeySource::Generator)));
        }
        if let Some((_, k)) = self.recipe_of(kind, id)? {
            return Ok(Some((k, KeySource::Script)));
        }
        if let Some((_, guid)) = self.ext_guid(kind, id)? {
            return Ok(Some((guid, KeySource::Imported)));
        }
        Ok(prop(MINTED_PROP)?.map(|k| (k, KeySource::Minted)))
    }

    /// Every keyed element at once, by (table, id): what [`Model::element_key`] gives one by one.
    pub fn element_keys(&self) -> Result<HashMap<(String, i64), String>, Error> {
        load_keys(self.sql(), "main")
    }

    /// Same as [`Model::element_key`], minting and storing a key (undoable property write)
    /// when the element has none, so the next export names it the same.
    pub fn ensure_element_key(&mut self, kind: &str, id: i64) -> Result<(String, KeySource), Error> {
        if let Some(k) = self.element_key(kind, id)? {
            return Ok(k);
        }
        let key = minted_key(kind, id);
        self.set_prop(kind, id, MINTED_PROP, Some((rusqlite::types::Value::Text(key.clone()), "")))?;
        Ok((key, KeySource::Minted))
    }
}

/// `raw` as a key of the revision contract (`^[A-Za-z0-9_$][A-Za-z0-9._#/:$-]*$`, at most 255
/// characters): other characters become `_`, a bad first character gets a `_` before it. A key
/// that is already valid stays as it is.
pub fn contract_key(raw: &str) -> String {
    let ok = |c: char| c.is_ascii_alphanumeric() || "._#/:-$".contains(c);
    let mut out: String = raw.chars().map(|c| if ok(c) { c } else { '_' }).collect();
    if !out.chars().next().is_some_and(|f| f.is_ascii_alphanumeric() || f == '_' || f == '$') {
        out.insert(0, '_');
    }
    out.truncate(255);
    out
}

impl Model {
    /// The keys of [`Model::element_keys`] in contract form (see [`contract_key`]) and unique.
    /// Elements are taken by (table, id). The first with a valid key keeps it; every other one
    /// is made valid, and where that clashes it gets `-r<recipe>` (the recipe that made it) or
    /// `-<table><id>`, and a counter if that still clashes. Names and labels are never touched.
    pub fn contract_keys(&self) -> Result<HashMap<(String, i64), String>, Error> {
        let raw = self.element_keys()?;
        let mut order: Vec<&(String, i64)> = raw.keys().collect();
        order.sort();
        let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut out = HashMap::with_capacity(raw.len());
        for k in &order {
            let r = &raw[*k];
            if contract_key(r) == *r && used.insert(r.clone()) {
                out.insert((*k).clone(), r.clone());
            }
        }
        for k in &order {
            if out.contains_key(*k) {
                continue;
            }
            let base = contract_key(&raw[*k]);
            let mut key = base.clone();
            if used.contains(&key) {
                let tail = match self.recipe_of(&k.0, k.1)? {
                    Some((rid, _)) => format!("-r{rid}"),
                    None => format!("-{}{}", k.0, k.1),
                };
                let stem: String = base.chars().take(255usize.saturating_sub(tail.len() + 8)).collect();
                key = format!("{stem}{tail}");
                let mut n = 2;
                while used.contains(&key) {
                    key = format!("{stem}{tail}-{n}");
                    n += 1;
                }
            }
            used.insert(key.clone());
            out.insert((*k).clone(), key);
        }
        Ok(out)
    }
}

/// The key [`Model::ensure_element_key`] mints for element `id` of `kind`: derived from both,
/// so a view that cannot write (or has not yet) names the element as the next export will.
pub fn minted_key(kind: &str, id: i64) -> String {
    format!("x/{kind}/{}", crate::new_guid(&format!("minted|{kind}|{id}")))
}

fn has_table(db: &Connection, schema: &str, name: &str) -> Result<bool, Error> {
    Ok(db
        .query_row(
            &format!("SELECT 1 FROM {schema}.sqlite_master WHERE type='table' AND name=?1"),
            [name],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Keys of every keyed element of `schema`, lowest precedence first so higher ones overwrite
/// (the order of [`Model::element_key`]).
pub(crate) fn load_keys(db: &Connection, schema: &str) -> Result<HashMap<(String, i64), String>, Error> {
    let mut out = HashMap::new();
    let mut put = |sql: String| -> Result<(), Error> {
        let mut st = db.prepare(&sql)?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?))
        })?;
        for row in rows {
            let (t, id, k) = row?;
            if let Some(k) = k.filter(|k| !k.is_empty()) {
                out.insert((t, id), k);
            }
        }
        Ok(())
    };
    let prop = |key: &str| {
        format!(
            "SELECT kind, ref, CAST(value AS TEXT) FROM {schema}.prop WHERE key='{}'",
            key.replace('\'', "''")
        )
    };
    if has_table(db, schema, "prop")? {
        put(prop(MINTED_PROP))?;
    }
    if has_table(db, schema, "ext_ref")? {
        put(format!("SELECT kind, ref, min(guid) FROM {schema}.ext_ref GROUP BY kind, ref"))?;
    }
    if has_table(db, schema, "recipe_part")? {
        // a tombstone keeps the id of a deleted element, which a new element may take again
        let live = if db
            .prepare(&format!("SELECT 1 FROM pragma_table_info('recipe_part', '{schema}') WHERE name='gone'"))?
            .exists([])?
        {
            " WHERE p.gone=0"
        } else {
            ""
        };
        put(format!(
            "SELECT p.tbl, p.el, {} FROM {schema}.recipe_part p JOIN {schema}.recipe r ON r.id=p.recipe{live}",
            crate::recipe::PART_KEY_EXPR
        ))?;
    }
    if has_table(db, schema, "prop")? {
        put(prop(KEY_PROP))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerSpec, WallSpec};
    use rusqlite::types::Value;

    #[test]
    fn precedence_generator_then_script_then_imported_then_minted() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let t = m
            .add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }])
            .unwrap();
        let mut walls = vec![];
        for i in 0..3 {
            let w = m
                .add_wall(&WallSpec {
                    a: (0.0, f64::from(i)),
                    b: (5.0, f64::from(i)),
                    level: lv,
                    base_offset: 0.0,
                    height: 3.0,
                    wall_type: t,
                    offset0: None,
                })
                .unwrap();
            walls.push(w);
        }
        assert_eq!(m.element_key("wall", walls[0]).unwrap(), None);
        m.sql()
            .execute("INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('f','2Gx1',?1,?2)", params!["wall", walls[1]])
            .unwrap();
        assert_eq!(
            m.element_key("wall", walls[1]).unwrap(),
            Some(("2Gx1".into(), KeySource::Imported))
        );
        m.set_prop("wall", walls[1], KEY_PROP, Some((Value::Text("b1/s01/wall".into()), ""))).unwrap();
        assert_eq!(
            m.element_key("wall", walls[1]).unwrap(),
            Some(("b1/s01/wall".into(), KeySource::Generator))
        );
        let a = m.ensure_element_key("wall", walls[0]).unwrap();
        assert_eq!(a.1, KeySource::Minted);
        assert_eq!(a.0, minted_key("wall", walls[0]), "known before it is stored");
        assert_eq!(m.ensure_element_key("wall", walls[0]).unwrap(), a, "a minted key is kept");
        let b = m.ensure_element_key("wall", walls[2]).unwrap();
        assert_ne!(a.0, b.0);
        // a file written before keys existed: no key until the first export asks, then the
        // same key every time, including after undo of nothing else
        assert_eq!(m.element_key("wall", walls[2]).unwrap().unwrap().1, KeySource::Minted);
        assert_eq!(m.ensure_element_key("wall", walls[2]).unwrap(), b);
        // a generator key beats a minted one
        m.set_prop("wall", walls[2], KEY_PROP, Some((Value::Text("b1/s01/wall-x/0".into()), ""))).unwrap();
        assert_eq!(m.element_key("wall", walls[2]).unwrap().unwrap().1, KeySource::Generator);
        // all at once: the same key per element as one by one
        let all = m.element_keys().unwrap();
        assert_eq!(all.len(), 3);
        for w in &walls {
            assert_eq!(all.get(&("wall".to_string(), *w)), m.element_key("wall", *w).unwrap().map(|k| k.0).as_ref());
        }
    }

    #[test]
    fn contract_keys_are_valid_unique_and_leave_valid_keys_alone() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let t = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        let mut ids = vec![];
        for i in 0..6 {
            let w = WallSpec { a: (0.0, f64::from(i)), b: (5.0, f64::from(i)), level: lv, base_offset: 0.0, height: 3.0, wall_type: t, offset0: None };
            ids.push(m.add_wall(&w).unwrap());
        }
        for (id, k) in ids.iter().zip(["Stone base", "Batten", "Batten", "b1/s01/wall/0", "Stone_base", "-Äx"]) {
            m.set_prop("wall", *id, KEY_PROP, Some((Value::Text(k.into()), ""))).unwrap();
        }
        let book = m.contract_keys().unwrap();
        let got: Vec<&str> = ids.iter().map(|id| book[&("wall".to_string(), *id)].as_str()).collect();
        // valid keys are kept (the first of two equal ones), the others are made valid and apart
        assert_eq!(got[1], "Batten");
        assert_eq!(got[3], "b1/s01/wall/0");
        assert_eq!(got[4], "Stone_base");
        assert_eq!(got[0], format!("Stone_base-wall{}", ids[0]));
        assert_eq!(got[2], format!("Batten-wall{}", ids[2]));
        assert_eq!(got[5], "_-_x");
        let mut u = got.clone();
        u.sort();
        u.dedup();
        assert_eq!(u.len(), 6);
        assert!(got.iter().all(|k| contract_key(k) == *k));
        // the stored key, which the user can read, is not changed
        assert_eq!(m.element_key("wall", ids[0]).unwrap().unwrap().0, "Stone base");
        // a long key stays within the limit
        assert_eq!(contract_key(&"a b".repeat(200)).len(), 255);
    }
}
