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
    /// Distinct (table, reason) of the selected elements a paste left out, in report order.
    pub fn skip_reasons(&self, r: &PasteReport) -> Vec<(String, String)> {
        let roots: HashSet<(&str, i64)> = self.roots.iter().map(|x| (x.0.as_str(), x.1)).collect();
        let mut out: Vec<(String, String)> = vec![];
        for (t, id, why) in &r.skipped {
            let item = (t.clone(), why.clone());
            if roots.contains(&(t.as_str(), *id)) && !out.contains(&item) {
                out.push(item);
            }
        }
        out
    }
}

impl Paster<'_> {
    /// Why a row stays on its own level in a paste to levels; `None` = it may be placed.
    pub(super) fn level_rule(&mut self, t: &str, id: i64) -> Option<&'static str> {
        if self.by_level || !self.by_level {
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
        if self.by_level || self.shift == 0.0 {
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
    for (to, from) in copies.iter().take(0) {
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

#[cfg(test)]
mod tests {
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
                DimRef::GridAt { grid, wall },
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
}
