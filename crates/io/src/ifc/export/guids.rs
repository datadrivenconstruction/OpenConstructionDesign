// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! GlobalIds of exported entities. Elements that came from an import keep their external id
//! (`ext_ref`); the others get a stable generated one. Read-only: nothing is written to the model.

use std::collections::{BTreeMap, HashMap, HashSet};

use ddc_model::Model;

use super::super::step::{compress_guid, hash128, is_global_id};

/// Tables an exported entity can be linked to in `ext_ref`.
const TABLES: [&str; 29] = [
    "wall",
    "slab",
    "comp",
    "room",
    "curtain_wall",
    "room_sep",
    "ceiling",
    "roof",
    "mesh",
    "mass",
    "col",
    "beam",
    "opening",
    "level",
    "site",
    "building",
    "project",
    "opening_fill",
    "grid",
    "mep_run",
    "stair",
    "railing",
    "ramp",
    "mep_system",
    "zone",
    "solid",
    "iso_footing",
    "strip_footing",
    "brace",
];

/// `ext_ref.kind` (table) of an exported entity kind; None — never imported 1:1.
pub(super) fn ext_kind(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "wall" => "wall",
        "slab" => "slab",
        "comp" => "comp",
        "space" => "room",
        "curtain" => "curtain_wall",
        "separator" => "room_sep",
        "ceiling" => "ceiling",
        "roof" => "roof",
        "mesh" => "mesh",
        "mass" => "mass",
        "col" => "col",
        "beam" => "beam",
        "opening" => "opening",
        "door" | "window" => "opening_fill",
        "storey" => "level",
        "site" => "site",
        "building" => "building",
        "project" => "project",
        "mep-run" => "mep_run",
        "stair" => "stair",
        "railing" => "railing",
        "ramp" => "ramp",
        "mep-sys" => "mep_system",
        "zone" => "zone",
        "iso_footing" => "iso_footing",
        "strip_footing" => "strip_footing",
        _ => return None,
    })
}

/// Row of an entity whose element is read back 1:1 but keyed apart from `ext_kind`: a solid, and
/// the part `g6/<kind>/<row>/<part>` of a structural element.
fn kept_row(kind: &str, id: i64) -> Option<(&'static str, i64)> {
    if kind == "solid" {
        return Some(("solid", id));
    }
    let mut it = kind.strip_prefix("g6/")?.split('/');
    let table = match it.next()? {
        "footing" => "iso_footing",
        "strip_footing" => "strip_footing",
        "brace" => "brace",
        _ => return None,
    };
    let row = it.next()?.parse().ok()?;
    it.next()?.parse::<i64>().ok()?;
    it.next().is_none().then_some((table, row))
}

/// IFC GlobalId from a native-rvt unique id: `<8-4-4-4-12 guid>-<8 hex element id>` maps to the
/// guid with its low 32 bits xor-ed by the element id; any other text is hashed.
pub(super) fn rvt_global_id(uid: &str) -> Option<String> {
    let u = uid.trim();
    if u.is_empty() {
        return None;
    }
    if u.len() == 45 && u.is_ascii() && u.as_bytes()[36] == b'-' {
        let hex: String = u[..36].chars().filter(|c| *c != '-').collect();
        if let (Ok(v), Ok(id)) = (
            u128::from_str_radix(&hex, 16),
            u32::from_str_radix(&u[37..], 16),
        ) {
            return Some(compress_guid(v ^ id as u128));
        }
    }
    Some(compress_guid(hash128(&format!("rvt:{u}"))))
}

/// `ifc`, `ifc:<project id>` or a named source `ifc|<file hash>`.
fn ifc_source(source: &str) -> bool {
    source == "ifc" || source.starts_with("ifc:") || source.starts_with("ifc|")
}

/// `uid:<meta.project_uid>`, or empty when the model has no tag.
fn project_tag(model: &Model) -> String {
    let t = super::post::project_salt(model);
    if t.is_empty() { t } else { format!("uid:{t}") }
}

/// How many of `elems` (ext_ref kind, GlobalId) carry the GlobalId this model's own export gives
/// a row that no file is linked to: elements the project wrote itself and is now reading back.
pub(crate) fn own_unlinked<'a>(model: &Model, elems: impl Iterator<Item = (&'a str, &'a str)>) -> Result<usize, String> {
    let e = |e: rusqlite::Error| format!("db: {e}");
    let sql = model.sql();
    // without a project tag the ids of two projects are alike
    if super::post::project_salt(model).is_empty() {
        return Ok(0);
    }
    let mut by_kind: std::collections::BTreeMap<&str, HashSet<&str>> = Default::default();
    {
        // once: ext_ref has no index by GlobalId alone
        let mut st = sql.prepare("SELECT guid FROM ext_ref").map_err(e)?;
        let linked: HashSet<String> = st.query_map([], |r| r.get(0)).map_err(e)?.collect::<Result<_, _>>().map_err(e)?;
        for (kind, guid) in elems {
            if !linked.contains(guid) {
                by_kind.entry(kind).or_default().insert(guid);
            }
        }
    }
    let mut ids = None;
    let mut n = 0;
    for (table, guids) in by_kind {
        // the name the exporter asks by
        let Some(asked) = [
            "wall", "slab", "comp", "space", "curtain", "separator", "ceiling", "roof", "mesh", "mass", "col", "beam",
            "opening", "mep-run", "stair", "railing", "ramp",
        ]
        .into_iter()
        .find(|k| ext_kind(k) == Some(table)) else {
            continue;
        };
        let mut st = sql
            .prepare(&format!(
                "SELECT id FROM \"{table}\" WHERE id NOT IN (SELECT ref FROM ext_ref WHERE kind='{table}') ORDER BY id"
            ))
            .map_err(e)?;
        let rows: Vec<i64> = st.query_map([], |r| r.get(0)).map_err(e)?.collect::<Result<_, _>>().map_err(e)?;
        // a new project has nothing of its own: the export's ids are not worked out for it
        if rows.is_empty() {
            continue;
        }
        if ids.is_none() {
            ids = Some(Guids::load(model)?);
        }
        let Some(ids) = ids.as_mut() else { continue };
        for id in rows {
            if guids.contains(ids.get(asked, id).trim_matches('\'')) {
                n += 1;
            }
        }
    }
    Ok(n)
}

/// Candidate GlobalId of one `ext_ref` row, with its rank (0 = main project, lower is better).
fn candidate(source: &str, guid: &str, main: &str) -> Option<(u8, String)> {
    if ifc_source(source) {
        // twins of one GlobalId are linked as `g~...`: one of them writes `g` again
        let guid = guid.split_once('~').map_or(guid, |x| x.0);
        // `g#1` links (extra pieces of one source element) are not GlobalIds
        return is_global_id(guid).then(|| (if source == main { 0 } else { 1 }, guid.to_string()));
    }
    let rvt_name = source.split('|').next().is_some_and(|b| b.contains("rvt"));
    let uid_form = guid.len() == 45 && guid.as_bytes().get(36) == Some(&b'-');
    if rvt_name || uid_form {
        return rvt_global_id(guid).map(|g| (2, g));
    }
    None
}

/// A GlobalId as its 22 characters: the registry holds several per element, without a heap
/// block each.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Gid([u8; 22]);

impl Gid {
    fn of(g: &str) -> Option<Self> {
        <[u8; 22]>::try_from(g.as_bytes()).ok().map(Gid)
    }

    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or_default()
    }
}

pub(super) struct Guids {
    /// (ext_ref kind, row) -> best (rank, GlobalId)
    ext: HashMap<(&'static str, i64), (u8, String)>,
    /// the row that keeps a GlobalId several rows claim (the others get a generated one)
    owner: HashMap<String, (&'static str, i64)>,
    /// every imported GlobalId; generated ids avoid them
    reserved: HashSet<String>,
    project: Option<String>,
    /// namespace of generated ids (main source; empty for a model that was never imported)
    seed: String,
    done: HashMap<(String, i64), Gid>,
    /// (parent GlobalId, part key) -> GlobalId the importer read for a folded part
    parts: HashMap<(String, String), String>,
    /// parts written so far per (parent kind, parent row, class): the next part key's number
    part_no: HashMap<(String, i64, String), usize>,
    used: HashSet<Gid>,
    /// (table, row) -> generation of a row created under an id a deleted row had (`gid_gen`)
    gens: HashMap<(String, i64), (i64, i64)>,
    pub warnings: Vec<String>,
    /// Elements whose cut by a joined element is not in the file, though their kind can hold it.
    pub cuts_lost: Vec<(String, i64)>,
}

/// Table of the row an entity is keyed by: an element (its `ext_ref` kind) and the property
/// and quantity sets written for that element alone. None: keyed otherwise.
fn row_table(kind: &str) -> Option<&'static str> {
    let own = match kind.split_once('-') {
        Some(("uprop" | "uparam", rest)) => rest.split('-').next().unwrap_or_default(),
        Some(("qto", "fill")) => "door",
        Some(("mass", _)) => "mass",
        _ => kind,
    };
    if own == "fill" {
        return Some("opening");
    }
    link_table(ext_kind(own)?)
}

/// Table of the row an `ext_ref.kind` links to; None: not a row with an id generation.
fn link_table(kind: &str) -> Option<&'static str> {
    match kind {
        "opening_fill" => Some("opening"),
        "room_sep" | "site" | "building" | "project" => None,
        t => TABLES.into_iter().find(|x| *x == t),
    }
}

impl Guids {
    pub(super) fn load(model: &Model) -> Result<Self, String> {
        let e = |e: rusqlite::Error| format!("db: {e}");
        let sql = model.sql();
        let has: i64 = sql
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='ext_ref'",
                [],
                |r| r.get(0),
            )
            .map_err(e)?;
        // (table, row) of an id a deleted row had -> (generation, last source link of the old row)
        let mut gens: HashMap<(String, i64), (i64, i64)> = HashMap::new();
        // a store from before generations has no such table
        if let Ok(mut st) = sql.prepare("SELECT tbl, id, gen, ext_upto FROM gid_gen WHERE gen>0") {
            let it = st
                .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))))
                .map_err(e)?;
            for r in it {
                let (k, g) = r.map_err(e)?;
                gens.insert(k, g);
            }
        }
        let mut rows: Vec<(String, String, String, i64)> = vec![];
        if has > 0 {
            let mut st = sql
                .prepare("SELECT source, guid, kind, ref, rowid FROM ext_ref ORDER BY source, guid")
                .map_err(e)?;
            let it = st
                .query_map([], |r| {
                    Ok(((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?), r.get::<_, i64>(4)?))
                })
                .map_err(e)?;
            for r in it {
                let (row, rowid): ((String, String, String, i64), i64) = r.map_err(e)?;
                // the source link of a deleted element whose id a new element took
                let stale = link_table(&row.2)
                    .and_then(|t| gens.get(&(t.to_string(), row.3)))
                    .is_some_and(|(_, upto)| rowid <= *upto);
                if !stale {
                    rows.push(row);
                }
            }
        }
        // main project = the IFC source with the most linked rows (ties: smallest name)
        let mut count: BTreeMap<&str, usize> = BTreeMap::new();
        for (src, ..) in &rows {
            if ifc_source(src) {
                *count.entry(src.as_str()).or_default() += 1;
            }
        }
        let mut main = "";
        let mut best = 0;
        for (src, n) in &count {
            if *n > best {
                (main, best) = (*src, *n);
            }
        }
        let project = main
            .strip_prefix("ifc:")
            .filter(|g| is_global_id(g))
            .map(str::to_string);
        let mut ext: HashMap<(&'static str, i64), (u8, String)> = HashMap::new();
        let mut reserved = HashSet::new();
        // what the source itself reported (bridge SourceIds frame) beats an id derived from its key
        let mut reported: HashMap<(String, String), String> = HashMap::new();
        // no such table in a store that never imported through a source
        if let Ok(mut st) =
            sql.prepare("SELECT source, guid, ifc_guid FROM src_base WHERE ifc_guid IS NOT NULL")
        {
            let it = st
                .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))
                .map_err(e)?;
            for r in it {
                let (k, g): ((String, String), String) = r.map_err(e)?;
                if is_global_id(&g) {
                    reported.insert(k, g);
                }
            }
        }
        for (src, guid, kind, id) in &rows {
            let known = reported.get(&(src.clone(), guid.clone()));
            let Some((rank, g)) = known
                .map(|g| (1, g.clone()))
                .or_else(|| candidate(src, guid, main))
            else {
                continue;
            };
            reserved.insert(g.clone());
            let Some(k) = TABLES.into_iter().find(|t| *t == kind.as_str()) else {
                continue;
            };
            let slot = ext.entry((k, *id)).or_insert((rank, g.clone()));
            if rank < slot.0 {
                *slot = (rank, g);
            }
        }
        let mut parts = HashMap::new();
        // a store from before parts were kept has no such table
        if let Ok(mut st) = sql.prepare("SELECT parent, part, guid FROM ext_part ORDER BY source") {
            let it = st
                .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get::<_, String>(2)?)))
                .map_err(e)?;
            for r in it {
                let (k, g): ((String, String), String) = r.map_err(e)?;
                if is_global_id(&g) {
                    reserved.insert(g.clone());
                    let parent = ddc_model::ifc_guid(&k.0).to_string();
                    parts.entry((parent, k.1)).or_insert(g);
                }
            }
        }
        let owner = Self::owners(model, &ext);
        let mut reserved = reserved;
        if let Some(p) = &project {
            reserved.insert(p.clone());
        }
        Ok(Guids {
            ext,
            owner,
            reserved,
            project,
            // never-imported models: the project tag keeps ids of different models apart
            seed: if main.is_empty() {
                project_tag(model)
            } else {
                main.to_string()
            },
            done: HashMap::new(),
            parts,
            part_no: HashMap::new(),
            used: HashSet::new(),
            gens,
            warnings: vec![],
            cuts_lost: vec![],
        })
    }

    /// Owner of each GlobalId claimed by more than one row: best source rank, then the lowest
    /// existing row (the original, not a copy), then table order. Rows that no longer exist do
    /// not hold an id.
    fn owners(
        model: &Model,
        ext: &HashMap<(&'static str, i64), (u8, String)>,
    ) -> HashMap<String, (&'static str, i64)> {
        let mut claims: HashMap<&str, Vec<(u8, i64, usize, &'static str)>> = HashMap::new();
        for ((k, id), (rank, g)) in ext {
            let t = TABLES.iter().position(|x| x == k).unwrap_or(usize::MAX);
            claims
                .entry(g.as_str())
                .or_default()
                .push((*rank, *id, t, *k));
        }
        let mut out = HashMap::new();
        for (g, mut v) in claims {
            v.sort();
            let pick = if v.len() == 1 {
                v[0]
            } else {
                // project, site and building have no row (ref 0)
                let alive = |c: &(u8, i64, usize, &'static str)| {
                    matches!(c.3, "project" | "site" | "building")
                        || model
                            .sql()
                            .query_row(
                                &format!("SELECT EXISTS(SELECT 1 FROM {} WHERE id=?1)", c.3),
                                [c.1],
                                |r| r.get::<_, i64>(0),
                            )
                            .map_or(true, |n| n != 0)
                };
                v.iter().copied().find(alive).unwrap_or(v[0])
            };
            out.insert(g.to_string(), (pick.3, pick.1));
        }
        out
    }

    /// Every (kind, id, GlobalId) given out so far.
    pub(super) fn issued(&self) -> impl Iterator<Item = (&str, i64, &str)> + '_ {
        self.done
            .iter()
            .map(|((k, i), g)| (k.as_str(), *i, g.as_str()))
    }

    /// Takes `g`, the id a type object had in an imported file, when no entity has it yet.
    pub(super) fn claim(&mut self, g: &str) -> bool {
        is_global_id(g) && !self.reserved.contains(g) && Gid::of(g).is_some_and(|g| self.used.insert(g))
    }

    /// This GlobalId came from an imported file.
    pub(super) fn is_imported(&self, g: &str) -> bool {
        self.reserved.contains(g)
    }

    /// The id of entity (`kind`, `id`), made from `key` alone and so the same in every export:
    /// `key` names the ids it hangs on.
    pub(super) fn derived(&mut self, kind: &str, id: i64, key: &str) -> String {
        let mut salt = 0u32;
        loop {
            let g = compress_guid(hash128(&if salt == 0 { key.to_string() } else { format!("{key}|#{salt}") }));
            if !self.taken(&g) {
                self.give((kind.to_string(), id), &g);
                return g;
            }
            salt += 1;
        }
    }

    /// An entity of this file has the id already.
    fn taken(&self, g: &str) -> bool {
        Gid::of(g).is_some_and(|g| self.used.contains(&g))
    }

    /// Gives `g` to the entity `key`.
    fn give(&mut self, key: (String, i64), g: &str) {
        if let Some(g) = Gid::of(g) {
            self.used.insert(g);
            self.done.insert(key, g);
        }
    }

    fn fresh(&mut self, kind: &str, id: i64) -> String {
        for salt in 0u32.. {
            let mut key = if self.seed.is_empty() {
                format!("{kind}:{id}")
            } else {
                format!("{}|{kind}:{id}", self.seed)
            };
            // a row under an id a deleted element had: never the deleted element's id
            let gen = (!self.gens.is_empty())
                .then(|| row_table(kind).map(|t| (t, id)).or_else(|| kept_row(kind, id)))
                .flatten()
                .and_then(|(t, row)| self.gens.get(&(t.to_string(), row)));
            if let Some((g, _)) = gen {
                key.push_str(&format!("~g{g}"));
            }
            if salt > 0 {
                key.push_str(&format!("|#{salt}"));
            }
            let g = compress_guid(hash128(&key));
            if !self.taken(&g) && !self.reserved.contains(&g) {
                return g;
            }
        }
        unreachable!("u32 salts exhausted")
    }

    /// GlobalId (quoted STEP string) of the entity (`kind`, `id`); the same pair always gives
    /// the same text within one export.
    pub(super) fn get(&mut self, kind: &str, id: i64) -> String {
        self.get_via(kind, id, &[])
    }

    /// GlobalId of a part of element `id` (`kind` is `<parent kind>-<part>/<n>`, `class` the IFC
    /// class written): the one the importer read for the same part of the parent, when the
    /// parent kept its imported id; otherwise as `get`. Parts are matched by class and order.
    pub(super) fn get_part(&mut self, kind: &str, id: i64, class: &str) -> String {
        let key = (kind.to_string(), id);
        if self.done.contains_key(&key) {
            return self.get(kind, id);
        }
        let Some(parent) = kind.split('/').next().and_then(|h| h.split('-').next()) else {
            return self.get(kind, id);
        };
        let n = self
            .part_no
            .entry((parent.to_string(), id, class.to_string()))
            .or_default();
        let part = format!("{class}#{n}");
        *n += 1;
        let want = self
            .done
            .get(&(parent.to_string(), id))
            .and_then(|pg| self.parts.get(&(pg.as_str().to_string(), part)))
            .cloned();
        match want {
            Some(w) if !self.taken(&w) => {
                self.give(key, &w);
                format!("'{w}'")
            }
            Some(w) => {
                self.warnings.push(format!(
                    "{kind} {id}: GlobalId {w} is already used, generated a new one"
                ));
                self.get(kind, id)
            }
            None => self.get(kind, id),
        }
    }

    /// GlobalId of a part of the entity `parent` that the importer folds into it (a port of a
    /// run, a fitting at its end): the one read for that part when the parent kept its imported
    /// id, else one derived from the parent's GlobalId and the part key, so it is the same in
    /// every export where the parent's id is. `kind`/`id` name the part itself.
    pub(super) fn get_child(&mut self, kind: &str, id: i64, parent: (&str, i64), class: &str) -> String {
        let key = (kind.to_string(), id);
        if let Some(g) = self.done.get(&key) {
            return format!("'{}'", g.as_str());
        }
        let Some(pg) = self.done.get(&(parent.0.to_string(), parent.1)).map(|g| g.as_str().to_string()) else {
            return self.get(kind, id);
        };
        let n = self
            .part_no
            .entry((parent.0.to_string(), parent.1, class.to_string()))
            .or_default();
        let part = format!("{class}#{n}");
        *n += 1;
        let g = match self.parts.get(&(pg.clone(), part.clone())) {
            Some(w) if !self.taken(w) => w.clone(),
            _ => {
                let mut salt = 0u32;
                loop {
                    let k = if salt == 0 { format!("{pg}|{part}") } else { format!("{pg}|{part}|#{salt}") };
                    let g = compress_guid(hash128(&k));
                    if !self.taken(&g) && !self.reserved.contains(&g) {
                        break g;
                    }
                    salt += 1;
                }
            }
        };
        self.give(key, &g);
        format!("'{g}'")
    }

    /// The row came from a file: it has a GlobalId of its own to keep.
    pub(super) fn is_linked(&self, kind: &str, id: i64) -> bool {
        ext_kind(kind).is_some_and(|k| self.ext.contains_key(&(k, id)))
    }

    /// As `get`, for an entity that stands for several imported rows (`via`: (table, row)): the
    /// first row with an imported GlobalId gives it.
    pub(super) fn get_via(&mut self, kind: &str, id: i64, via: &[(&'static str, i64)]) -> String {
        let key = (kind.to_string(), id);
        if let Some(g) = self.done.get(&key) {
            return format!("'{}'", g.as_str());
        }
        // of an element written in several parts the first one keeps its id
        let own = ext_kind(kind).map(|k| (k, id)).or_else(|| {
            kept_row(kind, id).filter(|k| self.ext.get(k).is_some_and(|(_, g)| !self.taken(g)))
        });
        let mut want = None;
        let mut lost: Option<(String, (&'static str, i64))> = None;
        for k in via.iter().chain(own.iter().filter(|_| via.is_empty())) {
            let Some((_, g)) = self.ext.get(k) else {
                continue;
            };
            match self.owner.get(g) {
                Some(o) if o == k => {
                    want = Some(g.clone());
                    break;
                }
                Some(o) => {
                    lost.get_or_insert((g.clone(), *o));
                }
                None => {}
            }
        }
        if want.is_none() && kind == "project" {
            want = self.project.clone();
        }
        if want.is_none() {
            if let Some((g, o)) = lost {
                self.warnings.push(format!(
                    "{kind} {id}: GlobalId {g} belongs to {} {}, generated a new one",
                    o.0, o.1
                ));
            }
        }
        let mut chosen = None;
        if let Some(w) = want {
            if self.taken(&w) {
                self.warnings.push(format!(
                    "{kind} {id}: GlobalId {w} is already used, generated a new one"
                ));
            } else {
                chosen = Some(w);
            }
        }
        let g = match chosen {
            Some(g) => g,
            None => self.fresh(kind, id),
        };
        self.give(key, &g);
        format!("'{g}'")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ifc::import::tests::SAMPLE_2X3;
    use crate::ifc::{export_ifc, export_ifc_with_warnings, import_ifc};
    use ddc_model::WallSpec;

    const WALL: &str = "0000000000000000000003";

    /// The kinds named in the import source too: one no test imports would else pass unseen.
    #[test]
    fn every_kind_linked_to_a_file_is_watched_for_reused_ids() {
        let (plan, commit) = (include_str!("../import.rs"), include_str!("../import/commit.rs"));
        let named = |text: &'static str, before: &str| -> Vec<&'static str> {
            text.split(before).skip(1).filter_map(|s| s.split('"').next()).collect()
        };
        let linked = named(plan, "link(&mut pl, \"");
        assert!(linked.contains(&"mass") && linked.contains(&"wall"), "{linked:?}");
        let done = named(commit, "lk.done(\"");
        assert!(done.contains(&"stair"), "{done:?}");
        // or its elements get a new GlobalId with every export
        let unkept: Vec<&&str> = linked.iter().chain(&done).filter(|k| !TABLES.contains(k)).collect();
        assert!(unkept.is_empty(), "not in TABLES: {unkept:?}");
        let mut missing: Vec<&str> = TABLES.into_iter().chain(linked).chain(done).collect();
        missing.retain(|k| !ddc_model::link_kind_watched(k));
        assert!(missing.is_empty(), "in neither phases::TRACKED nor gid_gen::UNTRACKED: {missing:?}");
    }

    #[test]
    fn a_part_of_a_structural_element_names_its_row() {
        assert_eq!(kept_row("solid", 7), Some(("solid", 7)));
        assert_eq!(kept_row("g6/footing/7/0", 0), Some(("iso_footing", 7)));
        assert_eq!(kept_row("g6/strip_footing/8/2", 0), Some(("strip_footing", 8)));
        assert_eq!(kept_row("g6/brace/9/0", 0), Some(("brace", 9)));
        for other in ["wall", "g6/raft/7/0", "g6/footing/7", "g6/qto/g6/footing/7/0", "g6/agg/brace/7", "g6/strip_footing_spline/7"] {
            assert_eq!(kept_row(other, 7), None, "{other}");
        }
    }

    fn imported() -> Model {
        let mut m = Model::open(":memory:").unwrap();
        import_ifc(&mut m, SAMPLE_2X3.as_bytes()).unwrap();
        m
    }

    /// The sample plus a site, a building and a second opening filled by a window.
    fn imported_full() -> Model {
        const EXTRA: &str = r"#90=IFCCARTESIANPOINT((2500.,200.,0.));
#91=IFCAXIS2PLACEMENT3D(#90,$,$);
#92=IFCLOCALPLACEMENT(#24,#91);
#93=IFCCARTESIANPOINT((450.,1300.));
#94=IFCAXIS2PLACEMENT2D(#93,$);
#95=IFCRECTANGLEPROFILEDEF(.AREA.,$,#94,900.,1000.);
#97=IFCEXTRUDEDAREASOLID(#95,#68,#21,400.);
#98=IFCSHAPEREPRESENTATION($,'Body','SweptSolid',(#97));
#99=IFCPRODUCTDEFINITIONSHAPE($,$,(#98));
#100=IFCOPENINGELEMENT('0000000000000000000012',$,'O2',$,$,#92,#99,$);
#101=IFCRELVOIDSELEMENT('0000000000000000000013',$,$,$,#41,#100);
#102=IFCWINDOW('0000000000000000000014',$,'W2',$,$,#92,$,$,1000.,900.);
#103=IFCRELFILLSELEMENT('0000000000000000000015',$,$,$,#100,#102);
#110=IFCSITE('0000000000000000000016',$,'S',$,$,$,$,$,.ELEMENT.,$,$,$,$,$);
#111=IFCBUILDING('0000000000000000000017',$,'B',$,$,$,$,$,.ELEMENT.,$,$,$);
";
        let src = SAMPLE_2X3.replacen(
            "ENDSEC;\nEND-ISO",
            &format!(
                "{EXTRA}ENDSEC;\nEND-ISO"
            ),
            1,
        );
        let mut m = Model::open(":memory:").unwrap();
        import_ifc(&mut m, src.as_bytes()).unwrap();
        m
    }

    fn count(m: &Model, table: &str) -> i64 {
        m.sql()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    fn links(m: &Model) -> Vec<(String, String, String)> {
        let mut st = m
            .sql()
            .prepare("SELECT source, kind, guid FROM ext_ref ORDER BY source, kind, guid")
            .unwrap();
        let rows = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        rows.map(|r| r.unwrap()).collect()
    }

    /// First argument of every entity line that is a well-formed GlobalId.
    fn global_ids(text: &str) -> Vec<String> {
        text.lines()
            .filter_map(|l| {
                let args = l.split_once('=')?.1.split_once('(')?.1;
                let g = args.strip_prefix('\'')?.get(..22)?;
                (args.as_bytes().get(23) == Some(&b'\'') && is_global_id(g)).then(|| g.to_string())
            })
            .collect()
    }

    fn all_unique(ids: &[String]) -> bool {
        ids.iter().collect::<HashSet<_>>().len() == ids.len()
    }

    #[test]
    fn imported_global_ids_survive_export_and_reimport() {
        let mut m = imported_full();
        let a = links(&m);
        let src = "ifc:0000000000000000000001".to_string();
        for (kind, g) in [
            ("project", "0000000000000000000001"),
            ("level", "0000000000000000000002"),
            ("wall", WALL),
            ("opening", "0000000000000000000006"),
            ("opening_fill", "0000000000000000000008"),
            ("opening", "0000000000000000000012"),
            ("opening_fill", "0000000000000000000014"),
            ("site", "0000000000000000000016"),
            ("building", "0000000000000000000017"),
        ] {
            let row = (src.clone(), kind.to_string(), g.to_string());
            assert!(a.contains(&row), "import did not link {row:?}");
        }
        let (text, warnings) = export_ifc_with_warnings(&m).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let ids = global_ids(&text);
        for (_, _, g) in &a {
            assert!(ids.contains(g), "export lost {g}");
        }
        assert!(all_unique(&ids));
        let mut m2 = Model::open(":memory:").unwrap();
        import_ifc(&mut m2, text.as_bytes()).unwrap();
        let b = links(&m2);
        for x in &a {
            assert!(b.contains(x), "lost {x:?}");
        }
        // the same file into the same model updates the linked rows, nothing is added
        let before = ["level", "wall", "opening"].map(|t| count(&m, t));
        import_ifc(&mut m, text.as_bytes()).unwrap();
        assert_eq!(["level", "wall", "opening"].map(|t| count(&m, t)), before);
        assert_eq!(links(&m), a);
    }

    #[test]
    fn duplicate_mapping_generates_a_new_id_with_a_warning() {
        let m = imported();
        // the opening is now also claimed (by another project) under the wall's GlobalId
        m.sql()
            .execute(
                "UPDATE ext_ref SET source='ifc:0000000000000000000099', guid=?1                  WHERE kind='opening' AND guid='0000000000000000000006'",
                [WALL],
            )
            .unwrap();
        let (text, warnings) = export_ifc_with_warnings(&m).unwrap();
        let ids = global_ids(&text);
        assert!(all_unique(&ids));
        assert_eq!(ids.iter().filter(|i| *i == WALL).count(), 1);
        assert!(text.contains(&format!("IFCWALL('{WALL}'")));
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    /// The wall that keeps `WALL` after an export and a re-import: its axis.
    fn wall_axis_of(m: &Model, guid: &str) -> [i64; 4] {
        m.sql()
            .query_row(
                "SELECT w.ax, w.ay, w.bx, w.by FROM wall w JOIN ext_ref e                  ON e.kind='wall' AND e.ref=w.id WHERE e.guid=?1",
                [guid],
                |r| {
                    let mut v = [0i64; 4];
                    for (i, x) in v.iter_mut().enumerate() {
                        *x = (r.get::<_, f64>(i)? * 1e4).round() as i64;
                    }
                    Ok(v)
                },
            )
            .unwrap()
    }

    #[test]
    fn a_copy_sharing_the_ext_ref_never_takes_the_original_id() {
        let mut m = imported();
        let one = |m: &Model, q: &str| -> i64 { m.sql().query_row(q, [], |r| r.get(0)).unwrap() };
        let wtype = one(&m, "SELECT id FROM wall_type LIMIT 1");
        let orig = wall_axis_of(&m, WALL);
        // the copy sits on a lower level (exported first) and is linked to the same GlobalId
        // through another project's source
        let low = m.add_level("Low", -3.0).unwrap();
        let copy = m
            .add_wall(&WallSpec {
                a: (30.0, 30.0),
                b: (34.0, 30.0),
                level: low,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wtype,
                offset0: None,
            })
            .unwrap();
        m.sql()
            .execute(
                "INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('ifc:0000000000000000000077',?1,'wall',?2)",
                rusqlite::params![WALL, copy],
            )
            .unwrap();
        let (text, warnings) = export_ifc_with_warnings(&m).unwrap();
        let ids = global_ids(&text);
        assert!(all_unique(&ids));
        assert_eq!(ids.iter().filter(|i| *i == WALL).count(), 1);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        let mut m2 = Model::open(":memory:").unwrap();
        import_ifc(&mut m2, text.as_bytes()).unwrap();
        assert_eq!(wall_axis_of(&m2, WALL), orig);
        // and the next export is the same text
        assert_eq!(text, export_ifc(&m).unwrap());
    }

    #[test]
    fn a_stale_claim_does_not_hold_an_id() {
        let mut m = imported();
        let wtype: i64 = m
            .sql()
            .query_row("SELECT id FROM wall_type LIMIT 1", [], |r| r.get(0))
            .unwrap();
        let level: i64 = m
            .sql()
            .query_row("SELECT id FROM level LIMIT 1", [], |r| r.get(0))
            .unwrap();
        let w = m
            .add_wall(&WallSpec {
                a: (30.0, 30.0),
                b: (34.0, 30.0),
                level,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wtype,
                offset0: None,
            })
            .unwrap();
        // a link to a row that is gone (deleting a wall keeps its link) must not block the id
        m.sql()
            .execute(
                "INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('ifc:0000000000000000000077','0000000000000000000055','wall',0)",
                [],
            )
            .unwrap();
        m.sql()
            .execute(
                "INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('ifc:0000000000000000000088','0000000000000000000055','wall',?1)",
                [w],
            )
            .unwrap();
        let (text, warnings) = export_ifc_with_warnings(&m).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(global_ids(&text).contains(&"0000000000000000000055".to_string()));
    }

    #[test]
    fn new_elements_get_stable_ids_and_rvt_ids_are_derived() {
        let m = imported();
        let one = |q: &str| -> i64 { m.sql().query_row(q, [], |r| r.get(0)).unwrap() };
        let (level, wtype) = (
            one("SELECT id FROM level LIMIT 1"),
            one("SELECT id FROM wall_type LIMIT 1"),
        );
        let mut m = m;
        let w = m
            .add_wall(&WallSpec {
                a: (10.0, 10.0),
                b: (14.0, 10.0),
                level,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wtype,
                offset0: None,
            })
            .unwrap();
        let t1 = export_ifc(&m).unwrap();
        assert_eq!(t1, export_ifc(&m).unwrap());
        let walls = |t: &str| -> Vec<String> {
            t.lines()
                .filter(|l| l.contains("=IFCWALL("))
                .map(|l| global_ids(l)[0].clone())
                .collect()
        };
        let ids = walls(&t1);
        assert_eq!(ids.len(), 2);
        assert!(ids.iter().any(|i| i == WALL));
        assert!(all_unique(&global_ids(&t1)));

        // the same wall linked to a native-rvt unique id
        let uid = "11111111-2222-3333-4444-555555555555-0000000a";
        m.sql()
            .execute(
                "INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('rvt|a.rvt',?1,'wall',?2)",
                rusqlite::params![uid, w],
            )
            .unwrap();
        let want = compress_guid(0x11111111222233334444555555555555u128 ^ 0xa);
        assert_eq!(rvt_global_id(uid).unwrap(), want);
        let t2 = export_ifc(&m).unwrap();
        assert!(walls(&t2).contains(&want));
        assert_eq!(t2, export_ifc(&m).unwrap());
    }

    #[test]
    fn rvt_ids_that_are_not_guid_shaped_are_hashed() {
        let g = rvt_global_id("some-id").unwrap();
        assert!(is_global_id(&g));
        assert_eq!(g, rvt_global_id("some-id").unwrap());
        assert!(rvt_global_id(" ").is_none());
    }

    #[test]
    fn a_new_wall_under_a_deleted_walls_id_never_gets_its_global_id() {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("L1", 0.0).unwrap();
        let layer = ddc_model::LayerSpec {
            material: "brick".into(),
            thickness: 0.2,
        };
        let t = m.add_wall_type("ext", &[layer]).unwrap();
        let spec = |x: f64| WallSpec {
            a: (x, 0.0),
            b: (x + 4.0, 0.0),
            level: lv,
            base_offset: 0.0,
            height: 3.0,
            wall_type: t,
            offset0: None,
        };
        let w = m.add_wall(&spec(0.0)).unwrap();
        // the one wall's GlobalId
        let wall_id = |m: &Model| {
            let text = export_ifc(m).unwrap();
            let line = text.lines().find(|l| l.contains("=IFCWALL(")).unwrap().to_string();
            global_ids(&line)[0].clone()
        };
        let old = wall_id(&m);
        m.delete_wall(w).unwrap();
        m.undo().unwrap();
        assert_eq!(wall_id(&m), old, "undo brings back the same element");
        m.delete_wall(w).unwrap();
        let again = m.add_wall(&spec(10.0)).unwrap();
        assert_eq!(again, w, "the id of the deleted last row is reused");
        let new = wall_id(&m);
        assert_ne!(new, old, "a new element must not take the deleted one's GlobalId");
        assert!(!export_ifc(&m).unwrap().contains(&old));
        assert_eq!(wall_id(&m), new, "stable across exports");
    }

    #[test]
    fn a_new_wall_under_a_deleted_imported_walls_id_never_gets_its_source_global_id() {
        let mut m = imported();
        let one = |sql: &str| -> i64 { m.sql().query_row(sql, [], |r| r.get(0)).unwrap() };
        let (w, lv, t) = (
            one("SELECT max(id) FROM wall"),
            one("SELECT min(id) FROM level"),
            one("SELECT wtype FROM wall ORDER BY id DESC LIMIT 1"),
        );
        assert!(export_ifc(&m).unwrap().contains(&format!("IFCWALL('{WALL}'")));
        m.delete_wall(w).unwrap();
        let again = m
            .add_wall(&WallSpec {
                a: (50.0, 50.0),
                b: (54.0, 50.0),
                level: lv,
                base_offset: 0.0,
                height: 3.0,
                wall_type: t,
                offset0: None,
            })
            .unwrap();
        assert_eq!(again, w, "the id of the deleted last row is reused");
        let text = export_ifc(&m).unwrap();
        assert!(!text.contains(WALL), "the deleted wall's source GlobalId is gone with it");
        m.undo().unwrap();
        m.undo().unwrap();
        let text = export_ifc(&m).unwrap();
        assert!(text.contains(&format!("IFCWALL('{WALL}'")), "undo brings the source wall back");
    }
}
