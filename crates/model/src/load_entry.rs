// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Entering gravity loads on elements: one operation for the assistant, MCP, CLI and the panel.
//! Values are characteristic, SI, downwards positive. Nothing is filled in by the program.

use rusqlite::{params, Connection};
use serde_json::{json, Value as J};

use crate::ops::Inv;
use crate::{check_src, Error, Model, LOAD_CATEGORIES};

/// Beyond any building load: a value above these is a wrong unit, not a load.
const LIMIT_AREA: f64 = 1.0e6;
const LIMIT_LINE: f64 = 1.0e7;
const LIMIT_POINT: f64 = 1.0e8;

/// Where on the element the value acts; stations in metres along the element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoadPlace {
    Area,
    Line { span: Option<(f64, f64)> },
    Point { x: f64 },
}

impl LoadPlace {
    fn kind(self) -> &'static str {
        match self {
            LoadPlace::Area => "area",
            LoadPlace::Line { .. } => "line",
            LoadPlace::Point { .. } => "point",
        }
    }

    fn takes(self, table: &str) -> bool {
        match self {
            LoadPlace::Area => table == "slab",
            LoadPlace::Line { .. } => matches!(table, "wall" | "beam" | "brace"),
            LoadPlace::Point { .. } => matches!(table, "beam" | "brace"),
        }
    }
}

/// What each `filter:<query>` load target of the project resolves to: (query, element keys). The
/// query language lives above the model, so the caller resolves it.
pub type LoadFilters = Vec<(String, Result<Vec<String>, String>)>;

/// The key a load names an element of `table` by.
pub fn load_key(table: &str, id: i64) -> Option<String> {
    prefix(table).map(|p| format!("{p}{id}"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct LoadSet {
    /// (table, id): slab, wall, beam, col, brace.
    pub targets: Vec<(String, i64)>,
    /// Load case by name; made with `category` when the project has none of that name.
    pub case: String,
    pub category: Option<String>,
    pub place: LoadPlace,
    /// Pa, N/m or N, downwards.
    pub value: f64,
    pub src: String,
    pub why: Option<String>,
    /// Write on top of a filter load of the same case that already acts on the element.
    pub add: bool,
    pub filters: LoadFilters,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadSetDone {
    /// (table, id, reason): not written because a filter load already acts there.
    pub held: Vec<(String, i64, String)>,
    pub changed: usize,
    pub same: usize,
    /// (table, id, reason); when not empty nothing was written.
    pub refused: Vec<(String, i64, String)>,
}

/// One load on one element.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadRow {
    pub id: i64,
    pub table: String,
    pub element: i64,
    pub case: String,
    pub category: String,
    pub kind: String,
    pub value: J,
    pub src: String,
    pub why: Option<String>,
    /// Total force on this element, N.
    pub force: f64,
    /// The query of the filter load this comes from; `set_loads` and `delete_loads` leave it.
    pub filter: Option<String>,
}

fn invalid<T>(why: &str) -> Result<T, Error> {
    Err(Error::Invalid(format!("load: {why}")))
}

fn gravity(category: &str) -> bool {
    category == "permanent" || category == "snow" || category.starts_with("imposed_")
}

fn prefix(table: &str) -> Option<&'static str> {
    match table {
        "slab" => Some("p:slab:"),
        "wall" => Some("p:wall:"),
        "beam" => Some("m:beam:"),
        "col" => Some("m:column:"),
        "brace" => Some("m:brace:"),
        _ => None,
    }
}

fn keys(target: &str) -> Vec<String> {
    match serde_json::from_str::<J>(target) {
        Ok(J::Array(a)) => a.iter().filter_map(J::as_str).map(str::to_string).collect(),
        _ => vec![target.to_string()],
    }
}

/// Stored downward loads of one case and kind, with their target keys.
fn stored(
    db: &Connection,
    case: i64,
    kind: &str,
) -> Result<Vec<(i64, Vec<String>, J, String, Option<String>, bool)>, Error> {
    let sql = "SELECT id, target, value, src, why, locked FROM load \
               WHERE lcase=?1 AND kind=?2 AND dir='-z' AND frame<>'local' ORDER BY id";
    let mut st = db.prepare(sql)?;
    let rows = st.query_map(params![case, kind], |r| {
        let target: String = r.get(1)?;
        let value: String = r.get(2)?;
        Ok((r.get(0)?, target, value, r.get(3)?, r.get(4)?, r.get::<_, i64>(5)? != 0))
    })?;
    let mut out = vec![];
    for row in rows {
        let (id, target, value, src, why, locked) = row?;
        out.push((id, keys(&target), serde_json::from_str(&value).unwrap_or(J::Null), src, why, locked));
    }
    Ok(out)
}

/// Same element, case and kind: an area load is one, a line or point load is told apart by where it is.
fn same_place(place: LoadPlace, v: &J) -> bool {
    let at = |k: &str| v.get(k).and_then(J::as_f64);
    let near = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() < 1e-6);
    match place {
        LoadPlace::Area => true,
        LoadPlace::Line { span: None } => at("x1").is_none() && at("x2").is_none(),
        LoadPlace::Line { span: Some((a, b)) } => near(at("x1"), a) && near(at("x2"), b),
        LoadPlace::Point { x } => near(at("x"), x),
    }
}

fn stored_value(place: LoadPlace, value: f64) -> J {
    match place {
        LoadPlace::Area => json!({ "p": value }),
        LoadPlace::Line { span: None } => json!({ "q1": value, "q2": value }),
        LoadPlace::Line { span: Some((a, b)) } => json!({ "q1": value, "q2": value, "x1": a, "x2": b }),
        LoadPlace::Point { x } => json!({ "f": value, "x": x }),
    }
}

impl Model {
    /// Length along a wall, beam or brace, m.
    fn load_length(&self, table: &str, id: i64) -> Result<f64, Error> {
        if table == "wall" {
            return self.wall_length(id);
        }
        let plan = self.line_of(table, id)?.plan_len();
        let sql = format!("SELECT bz - az FROM {table} WHERE id=?1");
        let rise: f64 = self.db.query_row(&sql, [id], |r| r.get(0))?;
        Ok(plan.hypot(rise))
    }

    fn inactive(&self, table: &str, id: i64) -> Result<bool, Error> {
        let has = "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='option_member'";
        if self.db.query_row(has, [], |r| r.get::<_, i64>(0))? == 0 {
            return Ok(false);
        }
        let sql = format!("SELECT {}", crate::stats::hidden_sql(&format!("'{table}'"), "?1"));
        Ok(self.db.query_row(&sql, params![id, None::<i64>], |r| r.get(0))?)
    }

    fn why_refused(&self, table: &str, id: i64, place: LoadPlace) -> Result<Option<String>, Error> {
        if prefix(table).is_none() || !place.takes(table) {
            let allowed = match place {
                LoadPlace::Area => "a slab",
                LoadPlace::Line { .. } => "a wall, beam or brace",
                LoadPlace::Point { .. } => "a beam or brace",
            };
            return Ok(Some(format!("{} loads go on {allowed}", place.kind())));
        }
        let sql = format!("SELECT count(*) FROM {table} WHERE id=?1");
        if self.db.query_row(&sql, [id], |r| r.get::<_, i64>(0))? == 0 {
            return Ok(Some("no such element".into()));
        }
        let reach = match place {
            LoadPlace::Line { span: Some((_, b)) } => b,
            LoadPlace::Point { x } => x,
            _ => return Ok(None),
        };
        let long = self.load_length(table, id)?;
        Ok((reach > long + 1e-6).then(|| format!("{reach:.3} m is beyond the element, {long:.3} m long")))
    }

    /// The load case `name`, or the new one to make.
    fn case_for(&self, name: &str, category: Option<&str>) -> Result<(Option<i64>, String), Error> {
        let cases = self.load_cases()?;
        let found =
            cases.iter().find(|c| c.name == name).or_else(|| cases.iter().find(|c| c.name.eq_ignore_ascii_case(name)));
        let category = match (found, category) {
            (Some(c), Some(k)) if c.category != k => {
                return invalid(&format!("load case \"{}\" is {}, not {k}", c.name, c.category))
            }
            (Some(c), _) => c.category.clone(),
            (None, Some(k)) => k.to_string(),
            (None, None) => return invalid(&format!("new load case \"{name}\": give its category")),
        };
        if !LOAD_CATEGORIES.contains(&category.as_str()) || !gravity(&category) {
            return invalid("only permanent, imposed and snow cases take these loads");
        }
        Ok((found.map(|c| c.id), category))
    }

    /// Puts one load on many elements: all or nothing, one undo step; repeating it changes nothing.
    pub fn set_loads(&mut self, set: &LoadSet) -> Result<LoadSetDone, Error> {
        check_src(&set.src)?;
        let v = set.value;
        let limit = match set.place {
            LoadPlace::Area => LIMIT_AREA,
            LoadPlace::Line { .. } => LIMIT_LINE,
            LoadPlace::Point { .. } => LIMIT_POINT,
        };
        if !v.is_finite() {
            return invalid("the value is not a number");
        }
        if v < 0.0 {
            return invalid("only downward loads are entered; uplift and horizontal loads are not supported yet");
        }
        if v == 0.0 {
            return invalid("a load of 0 is no load: delete it instead");
        }
        if v > limit {
            return invalid("the value is beyond any building load; check the unit");
        }
        let bad_place = match set.place {
            LoadPlace::Line { span: Some((a, b)) } => !(a >= 0.0 && b > a),
            LoadPlace::Point { x } => !(x >= 0.0),
            _ => false,
        };
        if bad_place {
            return invalid("the position along the element is not valid");
        }
        let name = set.case.trim();
        if name.is_empty() {
            return invalid("name the load case");
        }
        if set.targets.is_empty() {
            return invalid("no element given");
        }
        let (case, category) = self.case_for(name, set.category.as_deref())?;
        let mut targets = set.targets.clone();
        targets.sort();
        targets.dedup();

        let mut done = LoadSetDone::default();
        let kind = set.place.kind();
        let have = match case {
            Some(c) => stored(&self.db, c, kind)?,
            None => vec![],
        };
        let value = stored_value(set.place, v);
        // filter loads of this case and kind: entering the same case again would double them
        let filtered: Vec<LoadRow> = self
            .load_rows_with(Some(&targets), &set.filters)?
            .into_iter()
            .filter(|r| r.filter.is_some() && r.kind == kind && r.case.eq_ignore_ascii_case(name))
            .collect();
        let unresolved: Vec<String> = match case {
            Some(c) => self
                .loads(None)?
                .iter()
                .filter(|l| l.lcase == c && l.kind == kind)
                .filter_map(|l| l.target.strip_prefix("filter:"))
                .filter(|q| !set.filters.iter().any(|f| f.0 == *q && f.1.is_ok()))
                .map(str::to_string)
                .collect(),
            None => vec![],
        };
        // (key, loads to drop or cut off the key)
        let mut write: Vec<(String, Vec<i64>)> = vec![];
        for (table, id) in &targets {
            if let Some(why) = self.why_refused(table, *id, set.place)? {
                done.refused.push((table.clone(), *id, why));
                continue;
            }
            let key = format!("{}{id}", prefix(table).unwrap_or_default());
            let old: Vec<_> = have.iter().filter(|l| l.1.contains(&key) && same_place(set.place, &l.2)).collect();
            if old.iter().any(|l| l.5) {
                done.refused.push((table.clone(), *id, "its load is locked".into()));
                continue;
            }
            if matches!(old.as_slice(), [l] if l.2 == value && l.3 == set.src && l.4 == set.why) {
                done.same += 1;
                continue;
            }
            if !set.add {
                let hit = filtered.iter().find(|r| &r.table == table && r.element == *id);
                let held = match (hit, unresolved.first()) {
                    (Some(r), _) => Some(format!(
                        "load #{} from filter \"{}\" already acts in case {name}: add on top, or change that filter load",
                        r.id,
                        r.filter.as_deref().unwrap_or_default()
                    )),
                    (None, Some(q)) => Some(format!(
                        "filter load \"{q}\" in case {name} could not be resolved and may act here: add on top, or change that filter load"
                    )),
                    _ => None,
                };
                if let Some(why) = held {
                    done.held.push((table.clone(), *id, why));
                    continue;
                }
            }
            write.push((key, old.iter().map(|l| l.0).collect()));
        }
        if !done.refused.is_empty() || write.is_empty() {
            return Ok(done);
        }
        done.changed = write.len();
        let (set, value, name) = (set.clone(), value.to_string(), name.to_string());
        self.op("load_set", move |db| {
            let mut inv = Inv::default();
            let case = match case {
                Some(c) => c,
                None => {
                    db.execute(
                        "INSERT INTO load_case(name, category, self_weight, note, locked, src) \
                         VALUES (?1, ?2, 0, '', 0, ?3)",
                        params![name, category, set.src],
                    )?;
                    let c = db.last_insert_rowid();
                    inv = Inv::default().delete("load_case", "id", c).then(inv);
                    c
                }
            };
            for (key, old) in &write {
                for id in old {
                    inv = drop_key(db, *id, key, inv)?;
                }
                db.execute(
                    "INSERT INTO load(lcase, kind, target, frame, dir, value, grp, locked, src, why) \
                     VALUES (?1, ?2, ?3, 'global', '-z', ?4, NULL, 0, ?5, ?6)",
                    params![case, kind, key, value, set.src, set.why],
                )?;
                inv = Inv::default().delete("load", "id", db.last_insert_rowid()).then(inv);
            }
            Ok(((), 0, inv))
        })?;
        Ok(done)
    }

    /// Takes the loads off `targets`, of one case and kind when given; returns how many element
    /// loads went. A locked load stays.
    pub fn delete_loads(
        &mut self,
        targets: &[(String, i64)],
        case: Option<&str>,
        kind: Option<&str>,
    ) -> Result<usize, Error> {
        self.delete_loads_at(targets, case, kind, None)
    }

    /// [`Model::delete_loads`] of the loads at `place` only: the same stations along the element.
    pub fn delete_loads_at(
        &mut self,
        targets: &[(String, i64)],
        case: Option<&str>,
        kind: Option<&str>,
        place: Option<LoadPlace>,
    ) -> Result<usize, Error> {
        let rows: Vec<(i64, String)> = self
            .load_rows(Some(targets))?
            .into_iter()
            .filter(|r| case.is_none_or(|c| r.case.eq_ignore_ascii_case(c)) && kind.is_none_or(|k| r.kind == k))
            .filter(|r| place.is_none_or(|p| r.kind == p.kind() && same_place(p, &r.value)))
            .filter_map(|r| Some((r.id, format!("{}{}", prefix(&r.table)?, r.element))))
            .collect();
        let mut free = vec![];
        for (id, key) in rows {
            let locked: i64 = self.db.query_row("SELECT locked FROM load WHERE id=?1", [id], |r| r.get(0))?;
            if locked == 0 {
                free.push((id, key));
            }
        }
        if free.is_empty() {
            return Ok(0);
        }
        let n = free.len();
        self.op("load_delete_set", move |db| {
            let mut inv = Inv::default();
            for (id, key) in &free {
                inv = drop_key(db, *id, key, inv)?;
            }
            Ok(((), 0, inv))
        })?;
        Ok(n)
    }

    /// Stored loads element by element, of `targets` or of the whole model. Elements of inactive
    /// design options are left out of a whole-model list.
    pub fn load_rows(&self, targets: Option<&[(String, i64)]>) -> Result<Vec<LoadRow>, Error> {
        self.load_rows_with(targets, &Vec::new())
    }

    /// [`Model::load_rows`] with the filter loads on the elements their query hits.
    pub fn load_rows_with(
        &self,
        targets: Option<&[(String, i64)]>,
        filters: &LoadFilters,
    ) -> Result<Vec<LoadRow>, Error> {
        let cases = self.load_cases()?;
        let areas = self.slab_areas()?;
        let mut out = vec![];
        for l in self.loads(None)? {
            let Some(case) = cases.iter().find(|c| c.id == l.lcase) else { continue };
            // the same loads `set_loads` writes: downwards only, so none else is summed or deleted
            let upward =
                ["p", "q1", "q2", "f"].iter().any(|k| l.value.get(*k).and_then(J::as_f64).is_some_and(|x| x < 0.0));
            if l.dir != "-z" || l.frame == "local" || upward {
                continue;
            }
            let filter = l.target.strip_prefix("filter:");
            let hit = match filter {
                Some(q) => filters.iter().find(|f| f.0 == q).and_then(|f| f.1.clone().ok()).unwrap_or_default(),
                None => keys(&l.target),
            };
            for key in hit {
                let Some((table, element)) = ["slab", "wall", "beam", "col", "brace"]
                    .iter()
                    .find_map(|t| Some((*t, key.strip_prefix(prefix(t)?)?.parse::<i64>().ok()?)))
                else {
                    continue;
                };
                match targets {
                    Some(ts) if !ts.iter().any(|t| t.0 == table && t.1 == element) => continue,
                    None if self.inactive(table, element)? => continue,
                    _ => {}
                }
                let num = |k: &str| l.value.get(k).and_then(J::as_f64);
                let force = match l.kind.as_str() {
                    "area" if table == "slab" => num("p").unwrap_or(0.0) * areas.get(&element).copied().unwrap_or(0.0),
                    "line" => {
                        let q1 = num("q1").unwrap_or(0.0);
                        let long = self.load_length(table, element).unwrap_or(0.0);
                        let span = num("x2").unwrap_or(long) - num("x1").unwrap_or(0.0);
                        (q1 + num("q2").unwrap_or(q1)) / 2.0 * span
                    }
                    "point" => num("f").unwrap_or(0.0),
                    _ => 0.0,
                };
                out.push(LoadRow {
                    id: l.id,
                    table: table.to_string(),
                    element,
                    case: case.name.clone(),
                    category: case.category.clone(),
                    kind: l.kind.clone(),
                    value: l.value.clone(),
                    src: l.src.clone(),
                    why: l.why.clone(),
                    force,
                    filter: filter.map(str::to_string),
                });
            }
        }
        Ok(out)
    }
}

/// Takes `key` off load `id`; a load left with no target is deleted.
fn drop_key(db: &Connection, id: i64, key: &str, mut inv: Inv) -> Result<Inv, Error> {
    let target: String = db.query_row("SELECT target FROM load WHERE id=?1", [id], |r| r.get(0))?;
    let left: Vec<String> = keys(&target).into_iter().filter(|k| k != key).collect();
    if left.is_empty() {
        let back = Inv::default().restore(db, "load", "id", id)?;
        db.execute("DELETE FROM load WHERE id=?1", [id])?;
        inv = back.then(inv);
    } else {
        let back = Inv::default().sql("UPDATE load SET target=?1 WHERE id=?2", vec![target.into(), id.into()]);
        db.execute("UPDATE load SET target=?1 WHERE id=?2", params![J::from(left).to_string(), id])?;
        inv = back.then(inv);
    }
    Ok(inv)
}

#[cfg(test)]
mod tests {
    use crate::{LayerSpec, LoadFilters, LoadPlace, LoadSet, Model, SlabSpec};

    /// Three 6 x 6 m slabs one above another.
    fn storeys() -> (Model, Vec<(String, i64)>) {
        let mut m = Model::open(":memory:").unwrap();
        let st = m.add_slab_type("S 200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let slabs = (0..3)
            .map(|i| {
                let level = m.add_level(&format!("L{i}"), 3.0 * f64::from(i)).unwrap();
                let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 6.0), (0.0, 6.0)];
                let s = SlabSpec { level, slab_type: st, offset: 0.0, outer, holes: vec![] };
                ("slab".to_string(), m.add_slab(&s).unwrap())
            })
            .collect();
        (m, slabs)
    }

    fn set(targets: &[(String, i64)], value: f64) -> LoadSet {
        LoadSet {
            targets: targets.to_vec(),
            case: "Finishes".into(),
            category: Some("permanent".into()),
            place: LoadPlace::Area,
            value,
            src: "manual".into(),
            why: None,
            add: false,
            filters: vec![],
        }
    }

    fn total(m: &Model) -> f64 {
        m.load_rows(None).unwrap().iter().map(|r| r.force).sum()
    }

    #[test]
    fn deleting_one_place_keeps_the_other_loads_of_the_element() {
        let (mut m, _) = storeys();
        let wt = m.add_wall_type("W 200", &[LayerSpec { material: "Concrete".into(), thickness: 0.2 }]).unwrap();
        let level = m.level_list().unwrap()[0].0;
        let wall = crate::WallSpec {
            a: (0.0, 8.0),
            b: (6.0, 8.0),
            level,
            base_offset: 0.0,
            height: 2.8,
            wall_type: wt,
            offset0: None,
        };
        let on = vec![("wall".to_string(), m.add_wall(&wall).unwrap())];
        let span = |a, b| LoadPlace::Line { span: Some((a, b)) };
        for place in [span(0.0, 2.0), span(3.0, 5.0)] {
            m.set_loads(&LoadSet { place, ..set(&on, 4000.0) }).unwrap();
        }
        let n = m.delete_loads_at(&on, Some("Finishes"), Some("line"), Some(span(0.0, 2.0))).unwrap();
        assert_eq!(n, 1);
        assert_eq!(total(&m), 8000.0);
    }

    #[test]
    fn many_elements_in_one_step_and_a_repeat_changes_nothing() {
        let (mut m, slabs) = storeys();
        let done = m.set_loads(&set(&slabs, 2000.0)).unwrap();
        assert_eq!((done.changed, done.same), (3, 0));
        assert!((total(&m) - 216_000.0).abs() < 1.0, "{}", total(&m));
        let again = m.set_loads(&set(&slabs, 2000.0)).unwrap();
        assert_eq!((again.changed, again.same), (0, 3));
        assert_eq!(m.loads(None).unwrap().len(), 3);
        m.set_loads(&set(&slabs[..1], 3000.0)).unwrap();
        assert!((total(&m) - 252_000.0).abs() < 1.0, "{}", total(&m));
        assert_eq!(m.loads(None).unwrap().len(), 3);
        m.undo().unwrap();
        assert!((total(&m) - 216_000.0).abs() < 1.0, "undo of change: {}", total(&m));
        assert_eq!(m.delete_loads(&slabs[1..], Some("Finishes"), None).unwrap(), 2);
        assert!((total(&m) - 72_000.0).abs() < 1.0);
        m.undo().unwrap();
        m.undo().unwrap();
        assert!(m.loads(None).unwrap().is_empty() && m.load_cases().unwrap().is_empty());
    }

    #[test]
    fn a_refused_element_or_value_writes_nothing() {
        let (mut m, slabs) = storeys();
        let mut targets = slabs.clone();
        targets.push(("slab".into(), 999));
        let done = m.set_loads(&set(&targets, 2000.0)).unwrap();
        assert_eq!((done.changed, done.refused.len(), done.refused[0].1), (0, 1, 999));
        for value in [-2000.0, 0.0, f64::NAN, 5.0e6] {
            assert!(m.set_loads(&set(&slabs, value)).is_err(), "{value}");
        }
        let wind = LoadSet { category: Some("wind".into()), ..set(&slabs, 1.0) };
        assert!(m.set_loads(&wind).is_err());
        let line = LoadSet { place: LoadPlace::Line { span: None }, ..set(&slabs, 1.0) };
        assert_eq!(m.set_loads(&line).unwrap().refused.len(), 3);
        assert!(m.loads(None).unwrap().is_empty() && m.load_cases().unwrap().is_empty());
    }

    #[test]
    fn a_horizontal_load_is_neither_summed_nor_deleted_as_downwards() {
        let mut m = Model::open(":memory:").unwrap();
        let case = m.add_load_case(&crate::LoadCase {
            id: 0,
            name: "G".into(),
            category: "permanent".into(),
            self_weight: false,
            note: String::new(),
            locked: false,
            src: "manual".into(),
        });
        let push = crate::Load {
            id: 0,
            lcase: case.unwrap(),
            kind: "line".into(),
            target: "p:wall:1".into(),
            frame: "global".into(),
            dir: "x".into(),
            value: serde_json::json!({"q1": 500.0}),
            grp: None,
            locked: false,
            src: "manual".into(),
            why: None,
        };
        m.add_load(&push).unwrap();
        let walls = [("wall".to_string(), 1)];
        assert!(m.load_rows(Some(&walls)).unwrap().is_empty());
        assert_eq!(m.delete_loads(&walls, None, None).unwrap(), 0);
        assert_eq!(m.loads(None).unwrap().len(), 1);
    }

    #[test]
    fn a_filter_load_is_listed_and_holds_back_a_second_entry() {
        let mut m = Model::open(":memory:").unwrap();
        let case = m.add_load_case(&crate::LoadCase {
            id: 0,
            name: "G".into(),
            category: "permanent".into(),
            self_weight: false,
            note: String::new(),
            locked: false,
            src: "manual".into(),
        });
        let filtered = crate::Load {
            id: 0,
            lcase: case.unwrap(),
            kind: "line".into(),
            target: "filter:category=wall".into(),
            frame: "global".into(),
            dir: "-z".into(),
            value: serde_json::json!({"q1": 500.0, "x1": 0.0, "x2": 2.0}),
            grp: None,
            locked: false,
            src: "manual".into(),
            why: None,
        };
        m.add_load(&filtered).unwrap();
        let filters: LoadFilters = vec![("category=wall".into(), Ok(vec!["p:wall:1".into()]))];
        let walls = [("wall".to_string(), 1)];
        let rows = m.load_rows_with(Some(&walls), &filters).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].filter.as_deref(), Some("category=wall"));
        assert!((rows[0].force - 1000.0).abs() < 1e-9);
        assert_eq!(m.delete_loads(&walls, None, None).unwrap(), 0);
        assert_eq!(m.loads(None).unwrap().len(), 1);
    }
}
