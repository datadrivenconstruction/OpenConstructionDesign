// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Paste to other levels: an element without a level of its own, or one that lives only in its
//! host, is left out and the report names the reason.

use super::*;

/// The element belongs to the whole building, so another level has no copy of it.
pub const SKIP_NO_LEVEL: &str = "no_level";
/// A zone is the list of its rooms: without copied rooms it would be an empty name.
pub const SKIP_ROOMS: &str = "rooms";
/// A terrain copied without a known height: there is nothing to measure the new height from.
pub const SKIP_HEIGHT: &str = "height";

/// Text before the list of reasons in [`nothing_placed`].
pub const NOTHING_PLACED: &str = "paste: no element could be placed";
/// The only chosen level is the one the elements come from.
pub const SAME_LEVEL: &str = "paste: the elements are already on this level";

/// Tables without a level: a copy on another level would lie exactly on the original.
const NO_LEVEL: [&str; 3] = ["grid", "ref_plane", "view_def"];
/// Elements on a level that the clipboard has no form for.
const NOT_COPIED: [&str; 4] = ["freeform", "shell_elem", "gridshell", "steel_conn"];

/// Refusal of an empty paste with the distinct reasons of the selected elements, `table/reason`.
pub(super) fn nothing_placed(clip: &Clip, r: &PasteReport) -> Error {
    let why: Vec<String> = clip
        .skip_reasons(r)
        .into_iter()
        .map(|(t, w)| format!("{t}/{w}"))
        .collect();
    Error::Invalid(if why.is_empty() {
        NOTHING_PLACED.to_string()
    } else {
        format!("{NOTHING_PLACED}: {}", why.join(", "))
    })
}

impl Clip {
    /// Distinct (table, reason) of the selected elements and of the areas of their storey a paste
    /// left out, in report order.
    pub fn skip_reasons(&self, r: &PasteReport) -> Vec<(String, String)> {
        let roots: HashSet<(&str, i64)> = self.roots.iter().map(|x| (x.0.as_str(), x.1)).collect();
        let mut out: Vec<(String, String)> = vec![];
        for (t, id, why) in &r.skipped {
            let item = (t.clone(), why.clone());
            if (roots.contains(&(t.as_str(), *id)) || t == crate::area_scheme::SKIPPED_AREA) && !out.contains(&item) {
                out.push(item);
            }
        }
        out
    }
}

impl Paster<'_> {
    /// Why a row stays on its own level in a paste to levels; `None` = it may be placed.
    pub(super) fn level_rule(&mut self, t: &str, id: i64) -> Option<&'static str> {
        if !self.by_level {
            return None;
        }
        if NO_LEVEL.contains(&t) {
            if self.same_project {
                self.stays.insert((t.to_string(), id));
            }
            return Some(SKIP_NO_LEVEL);
        }
        match t {
            "zone" if !self.zone_has_rooms(id) => Some(SKIP_ROOMS),
            "toposolid" if self.clip.base_level.is_none() => Some(SKIP_HEIGHT),
            _ => None,
        }
    }

    /// Rooms are placed before zones, so the copies of this zone's rooms are known by now.
    fn zone_has_rooms(&self, zone: i64) -> bool {
        let Some(r) = self.clip.rows("zone_room") else {
            return false;
        };
        let at = |c: &str| r.cols.iter().position(|x| x == c);
        let (Some(zi), Some(ri)) = (at("zone"), at("room")) else {
            return false;
        };
        r.rows.iter().any(|x| {
            int(&x[zi]) == Some(zone)
                && int(&x[ri]).is_some_and(|v| self.lookup("room", v).is_some())
        })
    }

    /// Terrain keeps absolute heights: its copies move by the same step as everything else.
    pub(super) fn lift_terrains(&self) -> Result<(), Error> {
        if !self.by_level || self.shift == 0.0 {
            return Ok(());
        }
        for id in self
            .map
            .get("toposolid")
            .into_iter()
            .flat_map(|m| m.values())
        {
            crate::topo::lift_in(self.db, *id, self.shift)?;
        }
        Ok(())
    }
}

/// A footing that lost its host keeps the turn and the top it had under it.
pub(super) fn free_footing(t: &str, cols: &[String], v: &mut [Value]) {
    let at = |c: &str| cols.iter().position(|x| x == c);
    let copies: &[(&str, &str)] = match t {
        "iso_footing" => &[("rotation", "frot"), ("top_offset", "ftop")],
        "strip_footing" => &[("top_offset", "ftop")],
        _ => return,
    };
    for (to, from) in copies {
        if let (Some(i), Some(j)) = (at(to), at(from)) {
            v[i] = v[j].clone();
        }
    }
    if t == "iso_footing" {
        for i in ["ex", "ey"].into_iter().filter_map(at) {
            v[i] = Value::Real(0.0);
        }
    }
}

impl Model {
    /// [`Model::clip_copy`] for elements with absolute heights only (a terrain): their height
    /// is measured from `level`, the floor the user works on.
    pub fn clip_copy_at(&self, items: &[(&str, i64)], level: i64) -> Result<Clip, Error> {
        let mut clip = self.clip_copy(items)?;
        if clip.base_level.is_none() && clip.rows("toposolid").is_some_and(|r| !r.rows.is_empty()) {
            let got: Option<(String, f64)> = self
                .db
                .query_row(
                    "SELECT name,elevation FROM level WHERE id=?1",
                    [level],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((name, elevation)) = got {
                clip.levels.push((level, name, elevation));
                clip.base_level = Some(level);
            }
        }
        Ok(clip)
    }
}

impl Model {
    /// The level an element stands on: its own, else that of its host; `None`: it has none.
    fn level_of_element(&self, t: &str, id: i64) -> Result<Option<i64>, Error> {
        let Some((s, key)) = spec(t).and_then(|s| Some((s, s.id?))) else {
            return Ok(None);
        };
        let number = |col: &str| -> Result<Option<i64>, Error> {
            let sql = format!("SELECT {col} FROM {} WHERE {key}=?1", s.t);
            Ok(self.db.query_row(&sql, [id], |r| r.get::<_, Option<i64>>(0)).optional()?.flatten())
        };
        if let Some(base) = s.levels.first() {
            if let Some(level) = number(base)? {
                return Ok(Some(level));
            }
        }
        for &(col, parent) in s.owns {
            if let Some(host) = number(col)? {
                if let Some(level) = self.level_of_element(parent, host)? {
                    return Ok(Some(level));
                }
            }
        }
        if let Some((kind, host)) = s.poly {
            let sql = format!("SELECT {kind} FROM {} WHERE {key}=?1", s.t);
            let name: Option<String> = self.db.query_row(&sql, [id], |r| r.get(0)).optional()?.flatten();
            if let (Some(name), Some(host)) = (name, number(host)?) {
                if let Some(parent) = kind_table(s, &name) {
                    return self.level_of_element(parent, host);
                }
            }
        }
        Ok(None)
    }

    /// What stands on `level` as a clipboard snapshot for a copy of that level, `None` for
    /// nothing: elements whose own level it is. Datums, views and elements of another floor are
    /// left out; what has no clipboard form, and group members of other floors, come back in
    /// `unsupported`.
    pub fn clip_level(&self, level: i64) -> Result<Option<Clip>, Error> {
        let mut own: Vec<(&str, i64)> = vec![];
        for (t, id) in self.level_contents(level)? {
            let Some(s) = spec(t).filter(|_| !NO_LEVEL.contains(&t) && !NOT_COPIED.contains(&t)) else {
                continue;
            };
            let (Some(key), Some(base)) = (s.id, s.levels.first()) else {
                continue;
            };
            let sql = format!("SELECT EXISTS(SELECT 1 FROM {t} WHERE {key}=?1 AND {base}=?2)");
            if !own.contains(&(t, id)) && self.db.query_row(&sql, [id, level], |r| r.get(0))? {
                own.push((t, id));
            }
        }
        let mut left: Vec<(String, i64)> = vec![];
        for t in NOT_COPIED {
            if has_table(&self.db, t)? {
                let mut st = self.db.prepare(&format!("SELECT id FROM {t} WHERE level=?1 ORDER BY id"))?;
                for id in st.query_map([level], |r| r.get(0))? {
                    left.push((t.to_string(), id?));
                }
            }
        }
        if own.is_empty() && left.is_empty() {
            return Ok(None);
        }
        let all = self.group_expand(&own)?;
        let mut items: Vec<(&str, i64)> = vec![];
        for (t, id) in &all {
            // a group member of another floor would be doubled on the floor that stands there
            if self.level_of_element(t, *id)? == Some(level) {
                items.push((t.as_str(), *id));
            }
        }
        let mut clip = if items.is_empty() { Clip::default() } else { self.clip_copy_at(&items, level)? };
        // hosted members of a copied element are in the snapshot without being asked for
        let taken: HashSet<(String, i64)> = members(&clip).into_iter().collect();
        left.extend(all.iter().filter(|x| !taken.contains(*x)).cloned());
        clip.base_level = Some(level);
        clip.unsupported.extend(left);
        clip.keep_phases = true;
        Ok(Some(clip))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{has_table, spec, specs, Spec};
    use rusqlite::types::Value;
    use rusqlite::Connection;
    use crate::OpeningSpec;
    use crate::{
        ColumnSpec, DimKind, DimRef, DimSpec, FootingSpec, FootingStep, GridSpec, LayerSpec, Model,
        PadSpec, RoomSpec, TopoSpec, WallSpec, ZoneSpec,
    };

    /// Levels at 0, 3 and 6 m and a wall on the first one.
    fn base() -> (Model, [i64; 3], i64) {
        let mut m = Model::open(":memory:").unwrap();
        let lv = [("L1", 0.0), ("L2", 3.0), ("L3", 6.0)].map(|l| m.add_level(l.0, l.1).unwrap());
        let layer = LayerSpec {
            material: "Concrete".into(),
            thickness: 0.2,
        };
        let wall_type = m.add_wall_type("W", &[layer]).unwrap();
        let wall = m
            .add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (6.0, 0.0),
                level: lv[0],
                base_offset: 0.0,
                height: 3.0,
                wall_type,
                offset0: None,
            })
            .unwrap();
        (m, lv, wall)
    }

    fn count(m: &Model, t: &str) -> i64 {
        m.sql()
            .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
            .unwrap()
    }

    /// A paste to `level` is refused, names `why` and changes nothing.
    fn refused(m: &mut Model, items: &[(&str, i64)], level: i64, why: &str) {
        let clip = m.clip_copy(items).unwrap();
        let hash = m.content_hash().unwrap();
        let e = m
            .clip_paste_levels(&clip, &[level])
            .unwrap_err()
            .to_string();
        assert!(e.contains(why), "{e}");
        assert_eq!(m.content_hash().unwrap(), hash);
    }

    #[test]
    fn a_level_is_copied_with_what_stands_on_it_and_nothing_else() {
        let (mut m, lv, _) = base();
        m.add_room(&RoomSpec { level: lv[0], name: "r".into(), number: "1".into(), point: (3.0, 3.0), height: 2.7 })
            .unwrap();
        m.add_grid(&GridSpec::line("A", (2.0, -1.0), (2.0, 5.0))).unwrap();
        assert!(m.clip_level(lv[1]).unwrap().is_none());
        let clip = m.clip_level(lv[0]).unwrap().unwrap();
        m.clip_paste_levels(&clip, &[lv[2]]).unwrap();
        assert_eq!((count(&m, "wall"), count(&m, "room"), count(&m, "grid")), (2, 2, 1));
        assert!(m.clip_level(lv[2]).unwrap().is_some());
    }

    #[test]
    fn a_copy_of_a_level_keeps_what_is_demolished_demolished() {
        let (mut m, lv, wall) = base();
        let later = m.add_phase("Later", None).unwrap();
        m.set_element_phases(&[("wall", wall)], None, Some(Some(later))).unwrap();
        let hash = m.content_hash().unwrap();
        let clip = m.clip_level(lv[0]).unwrap().unwrap();
        let rep = m.clip_paste_levels(&clip, &[lv[2]]).unwrap();
        assert!(rep.demolition_dropped.is_empty(), "{:?}", rep.demolition_dropped);
        let copy = rep.created.iter().find(|c| c.0 == "wall").unwrap().1;
        assert_eq!(m.element_phase("wall", copy).unwrap(), m.element_phase("wall", wall).unwrap());
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), hash);
    }

    /// Two walls on one axis on two floors, each with an opening and a column beside it.
    fn two_floors(m: &mut Model, lv: [i64; 3], low: i64) -> [i64; 2] {
        let wall_type = m.sql().query_row("SELECT id FROM wall_type", [], |r| r.get(0)).unwrap();
        let w = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: lv[1], base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let high = m.add_wall(&w).unwrap();
        for (wall, kind, sill) in [(low, "door", 0.0), (high, "window", 0.9)] {
            m.add_opening(wall, &OpeningSpec { along: 1.0, width: 0.9, sill, height: 1.2, kind: kind.into() }).unwrap();
        }
        let member_type = m.add_catalog_member_type("R 400x400").unwrap();
        for level in [lv[0], lv[1]] {
            m.add_column(&ColumnSpec {
                level,
                top_level: None,
                member_type,
                structural: true,
                at: (10.0, 10.0),
                base_offset: 0.0,
                top_offset: 3.0,
                rotation: 0.0,
                top_at: None,
            })
            .unwrap();
        }
        [low, high]
    }

    /// Walls, openings (by their wall) and columns on each level.
    fn standing(m: &Model, lv: [i64; 3]) -> [[i64; 3]; 3] {
        let n = |sql: &str, level: i64| -> i64 { m.sql().query_row(sql, [level], |r| r.get(0)).unwrap() };
        lv.map(|l| {
            [
                n("SELECT count(*) FROM wall WHERE level=?1", l),
                n("SELECT count(*) FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level=?1", l),
                n("SELECT count(*) FROM col WHERE level=?1", l),
            ]
        })
    }

    #[test]
    fn a_group_on_two_floors_gives_only_what_stands_on_the_copied_one() {
        let (mut m, lv, low) = base();
        two_floors(&mut m, lv, low);
        let all: Vec<(&str, i64)> = [("wall", "SELECT id FROM wall"), ("col", "SELECT id FROM col")]
            .iter()
            .flat_map(|(t, sql)| {
                let mut st = m.sql().prepare(sql).unwrap();
                let ids: Vec<i64> = st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
                ids.into_iter().map(move |id| (*t, id))
            })
            .collect();
        m.group_create("G", &all).unwrap();
        assert_eq!(standing(&m, lv), [[1, 1, 1], [1, 1, 1], [0, 0, 0]]);
        let clip = m.clip_level(lv[1]).unwrap().unwrap();
        let mut left: Vec<&str> = clip.unsupported.iter().map(|x| x.0.as_str()).collect();
        left.sort_unstable();
        assert_eq!(left, ["col", "opening", "wall"]);
        m.clip_paste_levels(&clip, &[lv[2]]).unwrap();
        assert_eq!(standing(&m, lv), [[1, 1, 1], [1, 1, 1], [1, 1, 1]]);
        // three walls of 6 x 3 x 0.2 = 3.6 m3, each with one opening of 0.9 x 1.2 x 0.2 = 0.216 m3
        let volume: f64 = m.sql().query_row("SELECT sum(volume) FROM wall_qty", [], |r| r.get(0)).unwrap();
        assert!((volume - 10.152).abs() < 1e-6, "{volume}");
    }

    #[test]
    fn a_group_on_one_floor_is_copied_as_a_group() {
        let (mut m, lv, wall) = base();
        m.add_opening(wall, &OpeningSpec { along: 1.0, width: 0.9, sill: 0.0, height: 2.1, kind: "door".into() })
            .unwrap();
        m.group_create("G", &[("wall", wall)]).unwrap();
        let clip = m.clip_level(lv[0]).unwrap().unwrap();
        assert!(clip.unsupported.is_empty(), "{:?}", clip.unsupported);
        m.clip_paste_levels(&clip, &[lv[2]]).unwrap();
        assert_eq!((count(&m, "group_inst"), count(&m, "wall"), count(&m, "opening")), (2, 2, 2));
    }

    /// A bare row of `s` on `floor`, or on a host planted there, and the floor it must answer.
    fn plant(db: &Connection, s: &'static Spec, floor: i64, next: &mut i64) -> (i64, Option<i64>) {
        *next += 1;
        let id = *next;
        let mut st = db.prepare(&format!("PRAGMA table_info({})", s.t)).unwrap();
        let cols: Vec<(String, String, bool, bool, i64)> = st
            .query_map([], |r| {
                let free = r.get::<_, Option<String>>(4)?.is_none();
                Ok((r.get(1)?, r.get(2)?, r.get(3)?, free, r.get(5)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let mut set: Vec<(&str, Value)> = vec![];
        let mut answer = None;
        if let Some(base) = s.levels.first() {
            set.push((*base, Value::Integer(floor)));
            answer = Some(floor);
        } else if let Some(&(col, parent)) = s.owns.first() {
            let (host, at) = plant(db, spec(parent).unwrap(), floor, next);
            set.push((col, Value::Integer(host)));
            answer = at;
        } else if let Some((kind, col)) = s.poly {
            let (name, table) = s.kinds.first().copied().unwrap_or(("slab", "slab"));
            let (host, at) = plant(db, spec(table).unwrap(), floor, next);
            set.push((kind, Value::Text(name.into())));
            set.push((col, Value::Integer(host)));
            answer = at;
        }
        for (name, kind, not_null, free, key) in &cols {
            if set.iter().any(|x| x.0 == name.as_str()) {
                continue;
            }
            if Some(name.as_str()) == s.id {
                set.push((name.as_str(), Value::Integer(id)));
            } else if (*not_null && *free) || *key > 0 {
                // distinct per row, so a unique name or place does not collide
                let v = if kind.contains("TEXT") { Value::Text(id.to_string()) } else { Value::Integer(id) };
                set.push((name.as_str(), v));
            }
        }
        let names: Vec<&str> = set.iter().map(|x| x.0).collect();
        let marks = vec!["?"; set.len()].join(",");
        let sql = format!("INSERT INTO {} ({}) VALUES ({marks})", s.t, names.join(","));
        db.execute(&sql, rusqlite::params_from_iter(set.iter().map(|x| &x.1))).unwrap_or_else(|e| panic!("{}: {e}", s.t));
        (id, answer)
    }

    /// Every kind of the clipboard answers the floor of its own level or of its host.
    #[test]
    fn every_kind_of_the_clipboard_is_asked_for_its_level() {
        let (m, lv, _) = base();
        m.db.execute_batch("PRAGMA foreign_keys=OFF; PRAGMA ignore_check_constraints=ON;").unwrap();
        let mut next = 1000;
        for s in specs().filter(|s| s.id.is_some()) {
            if !has_table(&m.db, s.t).unwrap() {
                continue;
            }
            for floor in [lv[0], lv[1]] {
                let (id, answer) = plant(&m.db, s, floor, &mut next);
                assert_eq!(m.level_of_element(s.t, id).unwrap(), answer, "{}", s.t);
            }
        }
    }

    #[test]
    fn a_grid_and_a_reference_plane_have_no_level() {
        let (mut m, lv, _) = base();
        let g = m
            .add_grid(&GridSpec::line("A", (2.0, -1.0), (2.0, 5.0)))
            .unwrap();
        let p = m.add_ref_plane("P", (4.0, -1.0), (4.0, 5.0)).unwrap();
        refused(&mut m, &[("grid", g)], lv[1], "grid/no_level");
        refused(&mut m, &[("ref_plane", p)], lv[1], "ref_plane/no_level");
    }

    #[test]
    fn a_dimension_to_a_grid_keeps_the_one_grid_on_every_level() {
        let (mut m, lv, wall) = base();
        let grid = m
            .add_grid(&GridSpec::line("A", (2.0, -1.0), (2.0, 5.0)))
            .unwrap();
        m.add_dim(&DimSpec {
            level: lv[0],
            kind: DimKind::Linear,
            refs: vec![
                DimRef::WallEnd {
                    wall,
                    face: 0,
                    end: 0,
                },
                DimRef::GridAt { grid, wall, side: 0 },
            ],
            dir: (1.0, 0.0),
            side: 1.0,
            offset: 1.0,
            tier: 0,
            auto: false,
        })
        .unwrap();
        let hash = m.content_hash().unwrap();
        let clip = m.clip_copy(&[("wall", wall), ("grid", grid)]).unwrap();
        let rep = m.clip_paste_levels(&clip, &lv[1..]).unwrap();
        assert_eq!(rep.created.len(), 2, "{:?}", rep.created);
        assert_eq!(
            clip.skip_reasons(&rep),
            [("grid".to_string(), "no_level".to_string())]
        );
        assert_eq!(
            (count(&m, "grid"), count(&m, "wall"), count(&m, "dim")),
            (1, 3, 3)
        );
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), hash);
    }

    /// A wall from -0.5 to 6.0 over both storeys and a door on its floor, 0.5 over the wall base.
    /// Pasted to the level at 3.0 it stands 3.5 over the base, its body in the middle, at 1.45.
    #[test]
    fn a_door_pasted_to_an_upper_level_finds_the_wall_that_reaches_there() {
        let (mut m, lv, wall) = base();
        m.db.execute("UPDATE wall SET base_offset=-0.5, height=6.5 WHERE id=?1", [wall]).unwrap();
        let door = crate::OpeningSpec { along: 1.0, width: 0.9, sill: 0.5, height: 2.1, kind: "door".into() };
        let (o, c) = m.add_opening_typed(wall, &door, crate::Swing::default(), None).unwrap();
        let items = [("opening", o), ("comp", c)];
        let clip = m.clip_copy(&items).unwrap();
        let last = |m: &Model| -> [f64; 7] {
            let sql = "SELECT o.wall, o.along, o.sill, c.host_wall, c.x, c.z, c.level FROM opening o \
                       JOIN opening_comp l ON l.opening=o.id JOIN comp c ON c.id=l.comp ORDER BY o.id DESC LIMIT 1";
            m.sql().query_row(sql, [], |r| Ok([0, 1, 2, 3, 4, 5, 6].map(|i| r.get::<_, f64>(i).unwrap()))).unwrap()
        };
        let near = |a: [f64; 7], b: [f64; 7]| assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9), "{a:?} != {b:?}");
        // through the text clipboard too
        let text = crate::Clip::from_text(&clip.to_text()).unwrap();
        for clip in [&clip, &text] {
            m.clip_paste_levels(clip, &[lv[1]]).unwrap();
            assert_eq!(count(&m, "opening"), 2);
            let w = wall as f64;
            near(last(&m), [w, 1.0, 3.5, w, 1.45, 3.5, lv[0] as f64]);
            m.undo().unwrap();
        }
        // a wall of the level itself comes first and the door keeps its height over the base
        let wall_type = m.sql().query_row("SELECT wtype FROM wall", [], |r| r.get(0)).unwrap();
        let own = WallSpec { a: (0.0, 0.0), b: (6.0, 0.0), level: lv[1], base_offset: 0.0, height: 3.0, wall_type, offset0: None };
        let own = m.add_wall(&own).unwrap();
        m.clip_paste_levels(&clip, &[lv[1]]).unwrap();
        near(last(&m), [own as f64, 1.0, 0.5, own as f64, 1.45, 0.5, lv[1] as f64]);
        m.undo().unwrap();
        m.delete_wall(own).unwrap();
        // up to 5.0 there is no room for a head at 5.1
        m.db.execute("UPDATE wall SET height=5.5 WHERE id=?1", [wall]).unwrap();
        refused(&mut m, &items, lv[1], "host");
        m.db.execute("UPDATE wall SET height=5.7 WHERE id=?1", [wall]).unwrap();
        m.clip_paste_levels(&clip, &[lv[1]]).unwrap();
        assert!((last(&m)[2] - 3.5).abs() < 1e-9);
    }

    #[test]
    fn a_zone_goes_only_with_its_rooms() {
        let (mut m, lv, _) = base();
        let room = m
            .add_room(&RoomSpec {
                level: lv[0],
                name: "r".into(),
                number: "1".into(),
                point: (3.0, 3.0),
                height: 2.7,
            })
            .unwrap();
        let zone = m
            .add_zone(&ZoneSpec {
                name: "z".into(),
                rooms: vec![room],
            })
            .unwrap();
        refused(&mut m, &[("zone", zone)], lv[1], "zone/rooms");
        let hash = m.content_hash().unwrap();
        let clip = m.clip_copy(&[("zone", zone), ("room", room)]).unwrap();
        m.clip_paste_levels(&clip, &[lv[1]]).unwrap();
        let zones = m.zones().unwrap();
        let copy = zones.iter().find(|z| z.0 != zone).unwrap();
        assert_eq!(copy.1.rooms.len(), 1);
        assert_ne!(copy.1.rooms[0], room);
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), hash);
        // rooms alone do not join the zone of the floor below
        let clip = m.clip_copy(&[("room", room)]).unwrap();
        m.clip_paste_levels(&clip, &[lv[1]]).unwrap();
        assert_eq!((count(&m, "room"), count(&m, "zone_room")), (2, 1));
    }

    #[test]
    fn a_terrain_lands_at_the_height_of_the_new_level() {
        let (mut m, lv, _) = base();
        let topo = m
            .add_toposolid(&TopoSpec {
                name: "t".into(),
                thickness: 2.0,
                material: "earth".into(),
                points: vec![
                    (20.0, 0.0, 0.0),
                    (30.0, 0.0, 0.5),
                    (30.0, 10.0, 0.0),
                    (20.0, 10.0, -0.5),
                ],
                breaklines: vec![vec![(21.0, 1.0, 0.25), (29.0, 9.0, 0.25)]],
                ..Default::default()
            })
            .unwrap();
        m.add_pad(&PadSpec {
            topo,
            name: "p".into(),
            elevation: -0.25,
            slope: 0.0,
            thickness: 0.1,
            material: "gravel".into(),
            outline: vec![(22.0, 2.0), (26.0, 2.0), (26.0, 6.0), (22.0, 6.0)],
        })
        .unwrap();
        refused(&mut m, &[("toposolid", topo)], lv[2], "toposolid/height");
        let hash = m.content_hash().unwrap();
        let clip = m.clip_copy_at(&[("toposolid", topo)], lv[0]).unwrap();
        let rep = m.clip_paste_levels(&clip, &lv[1..]).unwrap();
        assert_eq!(rep.created.len(), 2, "{:?}", rep.skipped);
        let old = m.toposolid(topo).unwrap();
        for ((_, new), dz) in rep.created.iter().zip([3.0, 6.0]) {
            let t = m.toposolid(*new).unwrap();
            let z = |l: &[(f64, f64, f64)]| l.iter().map(|p| p.2).collect::<Vec<_>>();
            let up = |l: &[(f64, f64, f64)]| l.iter().map(|p| p.2 + dz).collect::<Vec<_>>();
            assert_eq!(z(&t.points), up(&old.points));
            assert_eq!(z(&t.breaklines[0]), up(&old.breaklines[0]));
            assert_eq!(m.pads(*new).unwrap()[0].1.elevation, dz - 0.25);
        }
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), hash);
    }

    #[test]
    fn a_footing_without_its_column_keeps_its_turn_and_top() {
        let (mut m, lv, _) = base();
        let member_type = m.add_catalog_member_type("R 400x400").unwrap();
        let column = m
            .add_column(&ColumnSpec {
                level: lv[0],
                top_level: Some(lv[1]),
                member_type,
                structural: true,
                at: (10.0, 10.0),
                base_offset: -0.3,
                top_offset: 0.0,
                rotation: 0.5,
                top_at: None,
            })
            .unwrap();
        let template = FootingSpec {
            level: lv[0],
            column: None,
            at: (0.0, 0.0),
            rotation: 0.0,
            round: false,
            steps: vec![FootingStep {
                w: 1.2,
                l: 1.0,
                h: 0.5,
            }],
            top_offset: 0.0,
            material: "Concrete".into(),
        };
        let f = m.footings_under_columns(&[column], &template).unwrap()[0];
        let clip = m.clip_copy(&[("iso_footing", f)]).unwrap();
        let rep = m.clip_paste_levels(&clip, &[lv[1]]).unwrap();
        let new = m.footing(rep.created[0].1).unwrap();
        assert_eq!((new.level, new.column, new.at), (lv[1], None, (10.0, 10.0)));
        assert!(
            (new.rotation - 0.5).abs() < 1e-9 && (new.top_offset + 0.3).abs() < 1e-9,
            "{new:?}"
        );
        // with its column the copy stands under the copied column
        let clip = m.clip_copy(&[("col", column), ("iso_footing", f)]).unwrap();
        let rep = m.clip_paste_levels(&clip, &[lv[1]]).unwrap();
        let id = |t: &str| rep.created.iter().find(|c| c.0 == t).unwrap().1;
        assert_eq!(
            m.footing(id("iso_footing")).unwrap().column,
            Some(id("col"))
        );
    }

    /// A shaft from 2.7 to 6 m pasted on the last level goes from 5.7 to 9 m: only there it cuts the
    /// 0.2 m floor at 7 m, by 1 x 2 = 2 m2 and 0.4 m3.
    #[test]
    fn a_shaft_keeps_its_height_on_the_last_level_and_cuts_there() {
        let (mut m, lv, _) = base();
        let layer = LayerSpec { material: "Concrete".into(), thickness: 0.2 };
        let slab_type = m.add_slab_type("S", &[layer]).unwrap();
        let outer = vec![(0.0, 0.0), (6.0, 0.0), (6.0, 5.0), (0.0, 5.0)];
        let slab = m.add_slab(&crate::SlabSpec { level: lv[2], slab_type, offset: 1.0, outer, holes: vec![] }).unwrap();
        let ring = vec![(1.0, 1.0), (2.0, 1.0), (2.0, 3.0), (1.0, 3.0)];
        let s = crate::ShaftSpec { level: lv[1], top_level: lv[2], base_offset: -0.3, top_offset: 0.0, ring };
        let shaft = m.add_shaft(&s).unwrap();
        assert!(m.shaft_cuts(shaft).unwrap().is_empty());
        let hash = m.content_hash().unwrap();
        let clip = m.clip_copy(&[("shaft", shaft)]).unwrap();
        let rep = m.clip_paste_levels(&clip, &[lv[2]]).unwrap();
        let new = rep.created.iter().find(|c| c.0 == "shaft").expect("the shaft is copied").1;
        let c = m.shaft(new).unwrap();
        assert_eq!((c.level, c.top_level, c.base_offset, c.top_offset), (lv[2], lv[2], -0.3, 3.0));
        assert_eq!(c.ring, m.shaft_ring(shaft).unwrap());
        let cuts = m.shaft_cuts(new).unwrap();
        assert!(cuts.len() == 1 && cuts[0].kind == "slab" && cuts[0].id == slab, "{}", cuts.len());
        assert!((cuts[0].area - 2.0).abs() < 1e-6 && (cuts[0].volume - 0.4).abs() < 1e-6, "{} {}", cuts[0].area, cuts[0].volume);
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), hash);
        assert!(m.shaft_cuts(shaft).unwrap().is_empty());
    }

    /// Levels at 0, 3 and 6 m: a storey copied onto the last one has no level for its tops.
    #[test]
    fn a_stair_a_column_and_a_ramp_keep_their_height_on_the_last_level() {
        let (mut m, lv, _) = base();
        let stair = m.add_stair(&crate::StairSpec::straight(lv[1], lv[2], (10.0, 0.0), 0.0)).unwrap();
        let member_type = m.add_catalog_member_type("R 400x400").unwrap();
        let col = m
            .add_column(&ColumnSpec {
                level: lv[1],
                top_level: Some(lv[2]),
                member_type,
                structural: true,
                at: (20.0, 0.0),
                base_offset: 0.0,
                top_offset: -0.2,
                rotation: 0.0,
                top_at: None,
            })
            .unwrap();
        // from 5.5 to 6 m: a rise of 0.5 at 1:12 is a run of 6 m
        let mut r = crate::RampSpec::new(lv[1], Some(lv[2]), vec![(30.0, 0.0), (36.0, 0.0)]);
        r.base_offset = 2.5;
        let ramp = m.add_ramp(&r).unwrap();
        let hash = m.content_hash().unwrap();
        let clip = m.clip_copy(&[("stair", stair), ("col", col), ("ramp", ramp)]).unwrap();
        let rep = m.clip_paste_levels(&clip, &[lv[2]]).unwrap();
        let id = |t: &str| rep.created.iter().find(|c| c.0 == t).map(|c| c.1);
        let new = id("stair").expect("the stair is copied");
        let s = m.stair(new).unwrap();
        assert_eq!((s.level, s.top_level, s.top_offset), (lv[2], lv[2], 3.0));
        assert_eq!(m.stair_layout(new).unwrap().z, (6.0, 9.0));
        let c = m.column(id("col").unwrap()).unwrap();
        assert_eq!((c.level, c.top_level), (lv[2], None));
        assert!((c.top_offset - 2.8).abs() < 1e-9, "{c:?}");
        let r = m.ramp(id("ramp").unwrap()).unwrap();
        assert_eq!((r.level, r.top_level, r.base_offset, r.top_offset), (lv[2], None, 2.5, 0.5));
        assert!((m.ramp_qty(id("ramp").unwrap()).unwrap().run - 6.0).abs() < 1e-9);
        // that copy on another level again: as high as before, not a storey higher
        let clip = m.clip_copy(&[("stair", new)]).unwrap();
        let rep = m.clip_paste_levels(&clip, &[lv[0]]).unwrap();
        assert_eq!(m.stair_layout(rep.created[0].1).unwrap().z, (0.0, 3.0));
        m.undo().unwrap();
        m.undo().unwrap();
        assert_eq!(m.content_hash().unwrap(), hash);
    }
}
