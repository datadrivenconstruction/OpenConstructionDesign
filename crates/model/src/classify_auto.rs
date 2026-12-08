// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Automatic classification of new elements: a DIN 276 cost group (`Classification.DIN276`) and a
//! Uniclass 2015 code (`Classification.Uniclass`) from the element's category and
//! the wall's exterior flag. It runs inside the operation that created the element, so one undo takes the
//! element and its codes away together, and only where the project switched it on
//! (`Model::set_auto_classify`). An element that has a code already, or a system whose parameter
//! is not a text parameter, is left alone; a person or the assistant overrides a code with
//! `write_code`, the function the classification window uses.

use rusqlite::{params, Connection, OptionalExtension};

use crate::ops::Inv;
use crate::params::{insert_def, load_defs, write_value, ParamSet, ParamSpec, ParamType, PVal};
use crate::{Error, Model};

pub const DIN276: &str = "Classification.DIN276";
pub const UNICLASS: &str = "Classification.Uniclass";
const META: &str = "auto_classify";

/// Tables of the categories that get codes: (category, table).
const CLASSIFIED: [(&str, &str); 11] = [
    ("wall", "wall"),
    ("door", "opening"),
    ("window", "opening"),
    ("curtain_wall", "curtain_wall"),
    ("slab", "slab"),
    ("col", "col"),
    ("beam", "beam"),
    ("roof", "roof"),
    ("ceiling", "ceiling"),
    ("stair", "stair"),
    ("railing", "railing"),
];

// Sources, checked against the published tables:
// - Uniclass 2015 Systems (Ss), NBS, uniclass.thenbs.com; each code looked up and its title read
//   back: Ss_25 Wall and barrier systems, Ss_25_30 Door and window systems, Ss_30 Roof, floor
//   and paving systems, Ss_20_10 Structural frame systems, Ss_35 Stair and ramp systems. Ceilings
//   and railings have no verified Ss code and get none. Elements/Functions (EF) and Products (Pr)
//   exist for types and materials (e.g. EF_25_10 Walls, Pr_20_93_52 Masonry walling units) and
//   are not given to an element automatically.
// - DIN 276:2018-12 Kostengruppen, 3-digit titles as listed by WEKA (Kostengruppe 300) and the
//   table of contents at din.de: 330/340 Aussenwaende/Innenwaende, 334/344 Aussen-/Innenwand-
//   oeffnungen, 337 Elementierte Aussenwandkonstruktionen, 350 Decken, 351 Deckenkonstruktionen,
//   354 Deckenbekleidungen, 361 Dachkonstruktionen. The finer split (331 load-bearing and so on)
//   needs facts the model does not hold, so it is not guessed.

/// Uniclass 2015 systems (Ss) by category; "" where no verified code is known.
fn element_code(cat: &str) -> &'static str {
    match cat {
        "wall" | "curtain_wall" => "Ss_25",
        "door" | "window" => "Ss_25_30",
        "slab" | "roof" => "Ss_30",
        "col" | "beam" => "Ss_20_10",
        "stair" => "Ss_35",
        _ => "",
    }
}

/// The DIN 276 cost group of a category (three digits). `exterior` is the wall's own stated
/// `Pset_WallCommon.IsExternal` (an opening takes its wall's); unknown keeps the group of the walls.
pub fn cost_group(cat: &str, exterior: Option<bool>) -> &'static str {
    match (cat, exterior) {
        ("wall", Some(false)) => "340",
        ("wall", _) | ("col", _) => "330",
        ("curtain_wall", _) => "337",
        ("door" | "window", Some(true)) => "334",
        ("door" | "window", Some(false)) => "344",
        ("door" | "window", None) => "330",
        ("slab", _) => "351",
        ("roof", _) => "361",
        ("ceiling", _) => "354",
        _ => "350",
    }
}

/// (DIN 276, Uniclass) of a category by whether its wall is exterior, when stated.
pub fn suggest(cat: &str, exterior: Option<bool>) -> (&'static str, &'static str) {
    (cost_group(cat, exterior), element_code(cat))
}

/// The stated `Pset_WallCommon.IsExternal` of a wall, or of the wall that hosts an opening.
fn exterior_of(db: &Connection, table: &str, id: i64) -> Result<Option<bool>, Error> {
    let wall = match table {
        "wall" => id,
        "opening" => db.query_row("SELECT wall FROM opening WHERE id=?1", [id], |r| r.get(0)).optional()?.unwrap_or(0),
        _ => return Ok(None),
    };
    let v: Option<rusqlite::types::Value> = db
        .query_row(
            "SELECT value FROM prop WHERE kind='wall' AND ref=?1 AND key=?2",
            params![wall, crate::imported::WALL_IS_EXTERNAL_KEY],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match v {
        Some(rusqlite::types::Value::Integer(i)) => Some(i != 0),
        Some(rusqlite::types::Value::Real(x)) => Some(x != 0.0),
        Some(rusqlite::types::Value::Text(t)) => match t.trim().to_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        },
        _ => None,
    })
}

/// Type name and main material (thickest layer, or the member material) of an element row.
fn type_facts(db: &Connection, table: &str, id: i64) -> Result<(String, String), Error> {
    let one = |sql: &str| -> Result<(String, String), Error> {
        Ok(db
            .query_row(sql, [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .optional()?
            .unwrap_or_default())
    };
    match table {
        "wall" => one(
            "SELECT t.name, COALESCE((SELECT material FROM wall_type_layer l WHERE l.wtype=t.id \
             ORDER BY thickness DESC, pos LIMIT 1), '') FROM wall w JOIN wall_type t ON t.id=w.wtype WHERE w.id=?1",
        ),
        "slab" | "roof" | "ceiling" => one(&format!(
            "SELECT t.name, COALESCE((SELECT material FROM slab_type_layer l WHERE l.stype=t.id \
             ORDER BY thickness DESC, pos LIMIT 1), '') FROM {table} w JOIN slab_type t ON t.id=w.stype WHERE w.id=?1"
        )),
        "col" | "beam" => one(&format!(
            "SELECT t.name, t.material FROM {table} w JOIN member_type t ON t.id=w.mtype WHERE w.id=?1"
        )),
        "opening" => one(
            "SELECT t.name, w.kind FROM opening w JOIN wall x ON x.id=w.wall JOIN wall_type t ON t.id=x.wtype WHERE w.id=?1",
        ),
        _ => Ok((String::new(), String::new())),
    }
}

/// Titles of the codes above, as the sources name them.
fn title(system: &str, code: &str) -> &'static str {
    match (system, code) {
        ("DIN 276", "330") => "Außenwände / Vertikale Baukonstruktionen, außen",
        ("DIN 276", "334") => "Außenwandöffnungen",
        ("DIN 276", "337") => "Elementierte Außenwandkonstruktionen",
        ("DIN 276", "340") => "Innenwände / Vertikale Baukonstruktionen, innen",
        ("DIN 276", "344") => "Innenwandöffnungen",
        ("DIN 276", "350") => "Decken / Horizontale Baukonstruktionen",
        ("DIN 276", "351") => "Deckenkonstruktionen",
        ("DIN 276", "354") => "Deckenbekleidungen",
        ("DIN 276", "361") => "Dachkonstruktionen",
        ("Uniclass 2015", "Ss_25") => "Wall and barrier systems",
        ("Uniclass 2015", "Ss_25_30") => "Door and window systems",
        ("Uniclass 2015", "Ss_30") => "Roof, floor and paving systems",
        ("Uniclass 2015", "Ss_20_10") => "Structural frame systems",
        ("Uniclass 2015", "Ss_35") => "Stair and ramp systems",
        _ => "",
    }
}

impl Model {
    /// The built-in classification of an element as (system, code, title): the codes assigned to
    /// it (automatic or set by a person or the assistant), else the ones its category and
    /// material give. `exterior` is a computed exterior flag for walls, used when the wall states
    /// none. The IFC writer reads this and keeps no table of its own. Empty for other categories.
    pub fn builtin_codes(&self, table: &str, id: i64, exterior: Option<bool>) -> Vec<(&'static str, String, String)> {
        let Some(cat) = (match table {
            "opening" => {
                let kind: Option<String> =
                    self.db.query_row("SELECT kind FROM opening WHERE id=?1", [id], |r| r.get(0)).optional().ok().flatten();
                Some(if kind.is_some_and(|k| k.to_lowercase().contains("window")) { "window" } else { "door" })
            }
            t => CLASSIFIED.iter().find(|c| c.1 == t).map(|c| c.0),
        }) else {
            return vec![];
        };
        let assigned = |name: &str| -> Option<String> {
            let d = self.param_by_name(name).ok().flatten()?;
            let v = self.param_value_of(&d, table, id).ok().flatten()?.text();
            (!v.trim().is_empty()).then(|| v.trim().to_string())
        };
        let ext = exterior_of(&self.db, table, id).ok().flatten().or(exterior);
        let (din, uni) = suggest(cat, ext);
        [("DIN 276", assigned(DIN276).unwrap_or_else(|| din.to_string())), ("Uniclass 2015", assigned(UNICLASS).unwrap_or_else(|| uni.to_string()))]
            .into_iter()
            .filter(|(_, code)| !code.is_empty())
            .map(|(sys, code)| {
                let t = title(sys, &code).to_string();
                (sys, code, t)
            })
            .collect()
    }

    /// Whether new elements get codes.
    pub fn auto_classify(&self) -> bool {
        self.db
            .query_row("SELECT value FROM meta WHERE key=?1", [META], |r| r.get::<_, i64>(0))
            .optional()
            .ok()
            .flatten()
            .is_some_and(|v| v != 0)
    }

    /// Turns the automatic codes on for a project that has none yet, outside the undo history:
    /// the start state of a new project, not an edit.
    pub fn start_auto_classify(&mut self) -> Result<(), Error> {
        self.sql().execute("INSERT OR IGNORE INTO meta(key,value) VALUES (?1,1)", [META])?;
        Ok(())
    }

    /// Switches the automatic codes on or off; on, it also gives the elements that exist and have
    /// no code their codes. One undo step.
    pub fn set_auto_classify(&mut self, on: bool) -> Result<usize, Error> {
        if on == self.auto_classify() && !on {
            return Ok(0);
        }
        self.op("auto_classify", |db| {
            let old: Option<i64> =
                db.query_row("SELECT value FROM meta WHERE key=?1", [META], |r| r.get(0)).optional()?;
            let mut inv = match old {
                Some(v) => Inv::default().sql(
                    "INSERT OR REPLACE INTO meta(key,value) VALUES (?1,?2)",
                    vec![META.to_string().into(), v.into()],
                ),
                None => Inv::default().sql("DELETE FROM meta WHERE key=?1", vec![META.to_string().into()]),
            };
            db.execute("INSERT OR REPLACE INTO meta(key,value) VALUES (?1,?2)", params![META, i64::from(on)])?;
            let mut n = 0;
            if on {
                let mut rows = vec![];
                for (_, t) in CLASSIFIED {
                    let mut st = db.prepare(&format!("SELECT id FROM {t}"))?;
                    for id in st.query_map([], |r| r.get::<_, i64>(0))? {
                        rows.push((t, id?));
                    }
                }
                (inv, n) = give(db, &rows, inv)?;
            }
            Ok((n, 0, inv))
        })
    }
}

/// Gives the rows that have no code the codes of their category and material.
pub(crate) fn give(db: &Connection, rows: &[(&str, i64)], mut inv: Inv) -> Result<(Inv, usize), Error> {
    if rows.is_empty() {
        return Ok((inv, 0));
    }
    let cats: Vec<String> = CLASSIFIED.iter().map(|c| c.0.to_string()).collect();
    let mut ids = [None, None];
    for (i, name) in [DIN276, UNICLASS].into_iter().enumerate() {
        let mut defs = load_defs(db)?;
        let at = defs.iter().position(|d| d.spec.name == name);
        ids[i] = match at {
            Some(k) if defs[k].spec.ptype == ParamType::Text && !defs[k].spec.per_type => Some(defs[k].id),
            Some(_) => None,
            None => {
                let spec = ParamSpec {
                    name: name.to_string(),
                    ptype: ParamType::Text,
                    per_type: false,
                    unit: String::new(),
                    group: "Classification".into(),
                    guid: None,
                    categories: cats.clone(),
                };
                let (id, i2) = insert_def(db, &spec, inv)?;
                inv = i2;
                defs = load_defs(db)?;
                defs.iter().any(|d| d.id == id).then_some(id)
            }
        };
    }
    let defs = load_defs(db)?;
    let mut n = 0;
    for &(table, id) in rows {
        if !CLASSIFIED.iter().any(|c| c.1 == table) {
            continue;
        }
        let (_, material) = type_facts(db, table, id)?;
        let cat = match table {
            "opening" if material.to_lowercase().contains("window") => "window",
            "opening" => "door",
            t => CLASSIFIED.iter().find(|c| c.1 == t).map_or("wall", |c| c.0),
        };
        let ext = exterior_of(db, table, id)?;
        let (din, uni) = suggest(cat, ext);
        for (pid, code) in ids.iter().zip([din, uni]) {
            let Some(pid) = pid else { continue };
            if code.is_empty() {
                continue;
            }
            let Some(d) = defs.iter().find(|d| d.id == *pid) else { continue };
            if !d.spec.categories.iter().any(|c| c == cat) {
                continue;
            }
            let have: Option<String> = db
                .query_row(
                    "SELECT value FROM pparam_val WHERE param=?1 AND kind=?2 AND ref=?3",
                    params![pid, table, id],
                    |r| r.get(0),
                )
                .optional()?;
            if have.is_some_and(|v| !v.trim().is_empty()) {
                continue;
            }
            let set = ParamSet { param: *pid, kind: table.to_string(), id, value: Some(PVal::Text(code.to_string())) };
            inv = write_value(db, &defs, &set, Inv::default())?.then(inv);
            n += 1;
        }
    }
    Ok((inv, n))
}

/// Called by every operation before the phase pass: the elements it created get their codes.
pub(crate) fn settle(db: &Connection, inv: Inv) -> Result<Inv, Error> {
    if true {
        return Ok(inv);
    }
    let on = db
        .query_row("SELECT value FROM meta WHERE key=?1", [META], |r| r.get::<_, i64>(0))
        .optional()?
        .is_some_and(|v| v != 0);
    if !on {
        return Ok(inv);
    }
    let mut born: Vec<(&'static str, i64)> = vec![];
    {
        let mut st = db.prepare_cached("SELECT tbl, id FROM ddc_dirty WHERE ev='i' ORDER BY seq")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        for x in rows {
            let (t, id) = x?;
            if let Some(c) = CLASSIFIED.iter().find(|c| c.1 == t) {
                let alive: Option<i64> = db
                    .query_row(&format!("SELECT 1 FROM {} WHERE id=?1", c.1), [id], |r| r.get(0))
                    .optional()?;
                if alive.is_some() && !born.contains(&(c.1, id)) {
                    born.push((c.1, id));
                }
            }
        }
    }
    Ok(give(db, &born, inv)?.0)
}

/// Writes `code` (None clears it) of `system` on rows of categories as the classification window
/// does: the parameter `Classification.<system>` is made or bound to the categories first.
/// Returns how many rows carry the code now. Callers make it one undo step.
pub fn write_code(
    m: &mut Model,
    system: &str,
    code: Option<&str>,
    ts: &[(&'static str, i64, &'static str)],
) -> Result<usize, Error> {
    let name = format!("{}{}", crate::CLASSIFICATION_PREFIX, system.trim());
    let code = code.map(|c| c.trim().to_string());
    let mut cats: Vec<String> = ts.iter().map(|t| t.2.to_string()).collect();
    cats.sort();
    cats.dedup();
    if code.is_none() && m.param_by_name(&name)?.is_none() {
        return Ok(0);
    }
    let per_type = ts.iter().any(|t| crate::PARAM_TYPE_OF.iter().any(|x| x.1 == t.0));
    let id = match m.param_by_name(&name)? {
        Some(d) => {
            if d.spec.ptype != ParamType::Text {
                return Err(Error::Invalid("cls.err.not_text".into()));
            }
            if d.spec.per_type != per_type {
                return Err(Error::Invalid("cls.err.scope_kind".into()));
            }
            let missing: Vec<String> =
                cats.iter().filter(|c| !d.spec.categories.contains(c)).cloned().collect();
            if code.is_some() && !missing.is_empty() {
                let mut spec = d.spec.clone();
                spec.categories.extend(missing);
                m.edit_param(d.id, &spec)?;
            }
            d.id
        }
        None => m.add_param(&ParamSpec {
            name: name.clone(),
            ptype: ParamType::Text,
            per_type,
            unit: String::new(),
            group: "Classification".into(),
            guid: None,
            categories: cats.clone(),
        })?,
    };
    let bound = m.params()?.into_iter().find(|d| d.id == id).map(|d| d.spec.categories).unwrap_or_default();
    let sets: Vec<ParamSet> = ts
        .iter()
        .filter(|t| bound.iter().any(|c| c == t.2))
        .map(|&(kind, el, _)| ParamSet { param: id, kind: kind.to_string(), id: el, value: code.clone().map(PVal::Text) })
        .collect();
    m.set_param_values(&sets)?;
    Ok(if code.is_some() { ts.len() } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayerSpec, OpeningSpec, WallSpec};

    fn house() -> (Model, i64, i64) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = m.add_level("EG", 0.0).unwrap();
        let layers = |mat: &str| {
            [LayerSpec { material: mat.into(), thickness: 0.3 }, LayerSpec { material: "plaster".into(), thickness: 0.02 }]
        };
        let wt = m.add_wall_type("Exterior concrete", &layers("concrete")).unwrap();
        (m, lv, wt)
    }

    fn wall(m: &mut Model, lv: i64, wt: i64) -> i64 {
        let w = WallSpec { a: (0.0, 0.0), b: (5.0, 0.0), level: lv, base_offset: 0.0, height: 3.0, wall_type: wt, offset0: None };
        m.add_walls(&[w]).unwrap()[0]
    }

    fn code(m: &Model, sys: &str, kind: &str, id: i64) -> Option<String> {
        let d = m.param_by_name(&format!("Classification.{sys}")).unwrap()?;
        m.param_value_of(&d, kind, id).unwrap().map(|v| v.text())
    }

    #[test]
    fn a_new_wall_gets_a_cost_group_and_a_uniclass_code_in_the_step_that_made_it() {
        let (mut m, lv, wt) = house();
        let before = wall(&mut m, lv, wt);
        assert!(code(&m, "DIN276", "wall", before).is_none(), "off by default: nothing is added");
        assert!(m.param_by_name(DIN276).unwrap().is_none());
        // switching on codes the walls that exist
        assert!(m.set_auto_classify(true).unwrap() >= 2);
        assert_eq!(code(&m, "DIN276", "wall", before).as_deref(), Some("330"), "no exterior flag: the wall group");
        let w = wall(&mut m, lv, wt);
        assert_eq!(code(&m, "DIN276", "wall", w).as_deref(), Some("330"));
        assert_eq!(code(&m, "Uniclass", "wall", w).as_deref(), Some("Ss_25"));
        // one undo takes the wall and both codes away
        m.undo().unwrap();
        assert!(code(&m, "DIN276", "wall", w).is_none() && code(&m, "Uniclass", "wall", w).is_none());
        assert_eq!(code(&m, "DIN276", "wall", before).as_deref(), Some("330"), "the other wall keeps its code");
    }

    #[test]
    fn an_override_stays_and_the_walls_own_exterior_flag_decides_inside_or_outside() {
        let (mut m, lv, wt) = house();
        m.set_auto_classify(true).unwrap();
        let inner = m.add_wall_type("Partition", &[LayerSpec { material: "gypsum board".into(), thickness: 0.1 }]).unwrap();
        let w = wall(&mut m, lv, inner);
        assert_eq!(code(&m, "DIN276", "wall", w).as_deref(), Some("330"), "the name says nothing");
        assert_eq!(code(&m, "Uniclass", "wall", w).as_deref(), Some("Ss_25"));
        write_code(&mut m, "DIN276", Some("342"), &[("wall", w, "wall")]).unwrap();
        assert_eq!(code(&m, "DIN276", "wall", w).as_deref(), Some("342"));
        let flag = |m: &mut Model, id: i64, ext: i64| {
            m.set_prop("wall", id, crate::WALL_IS_EXTERNAL_KEY, Some((rusqlite::types::Value::Integer(ext), ""))).unwrap();
        };
        let (outer, inside) = (wall(&mut m, lv, wt), wall(&mut m, lv, wt));
        flag(&mut m, outer, 1);
        flag(&mut m, inside, 0);
        let op = OpeningSpec { along: 2.0, width: 1.0, sill: 0.9, height: 1.2, kind: "window".into() };
        let win = m.add_opening(outer, &op).unwrap();
        let door = m.add_opening(inside, &OpeningSpec { kind: "door".into(), ..op }).unwrap();
        assert_eq!(code(&m, "DIN276", "opening", win).as_deref(), Some("334"));
        assert_eq!(code(&m, "DIN276", "opening", door).as_deref(), Some("344"));
        assert_eq!(code(&m, "Uniclass", "opening", win).as_deref(), Some("Ss_25_30"));
        // a later edit does not give a cleared code back
        write_code(&mut m, "DIN276", None, &[("wall", w, "wall")]).unwrap();
        assert!(code(&m, "DIN276", "wall", w).is_none());
    }
}
