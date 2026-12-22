// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Ceilings of rooms -> IfcRelCoversSpaces, one relation per room with all its ceilings.

use std::collections::BTreeMap;

use ddc_geom::poly::{area, overlap_area, triangulate};
use ddc_geom::{v2, V2};
use ddc_model::Model;

use super::{db, list, r, Ctx};

/// A room outline: box, and per ring its sign (hole: -1) and triangles.
struct Outline {
    space: u32,
    lo: V2,
    hi: V2,
    rings: Vec<(f64, Vec<Vec<V2>>)>,
}

fn points(ring: &[(f64, f64)]) -> Vec<V2> {
    ring.iter().map(|p| v2(p.0, p.1)).collect()
}

/// +1 for the outer ring, -1 for a hole.
fn sign(k: usize) -> f64 {
    if k == 0 { 1.0 } else { -1.0 }
}

fn bounds(ring: &[V2]) -> (V2, V2) {
    ring.iter().fold((v2(f64::MAX, f64::MAX), v2(f64::MIN, f64::MIN)), |(lo, hi), p| {
        (v2(lo.x.min(p.x), lo.y.min(p.y)), v2(hi.x.max(p.x), hi.y.max(p.y)))
    })
}

/// IFC lets a covering cover one space only: a ceiling goes to the room of its level that holds
/// more than half of its area, and a ceiling shared by rooms more evenly stays without one.
pub(super) fn ceilings(c: &mut Ctx, model: &Model, room_spaces: &BTreeMap<i64, u32>) -> Result<(), String> {
    let e = |e: ddc_model::Error| e.to_string();
    let pairs = |sql: &str| -> Result<Vec<(i64, i64)>, String> {
        let mut st = model.sql().prepare(sql).or_else(db)?;
        let rows = st.query_map([], |x| Ok((x.get(0)?, x.get(1)?))).or_else(db)?;
        rows.collect::<Result<_, _>>().or_else(db)
    };
    let found = pairs("SELECT id, level FROM ceiling ORDER BY id")?;
    if found.is_empty() {
        return Ok(());
    }
    let mut rooms: BTreeMap<i64, Vec<(i64, Outline)>> = BTreeMap::new();
    for (id, level) in pairs("SELECT id, level FROM room ORDER BY id")? {
        let (Some(&space), Some(rings)) = (room_spaces.get(&id), c.room_rings.get(&id)) else { continue };
        let rings: Vec<Vec<V2>> = rings.iter().map(|x| points(x)).collect();
        let Some(outer) = rings.first() else { continue };
        let (lo, hi) = bounds(outer);
        let rings = rings
            .iter()
            .enumerate()
            .map(|(k, q)| (sign(k), triangulate(q).iter().map(|t| t.map(|i| q[i]).to_vec()).collect()))
            .collect();
        rooms.entry(level).or_default().push((id, Outline { space, lo, hi, rings }));
    }
    let mut covers: BTreeMap<i64, (u32, Vec<u32>)> = BTreeMap::new();
    for (id, level) in found {
        let Some(&ent) = c.prod.get(&("ceiling".to_string(), id)) else { continue };
        let rings: Vec<Vec<V2>> = model.ceiling_rings(id).map_err(e)?.iter().map(|x| points(x)).collect();
        let Some(outer) = rings.first() else { continue };
        let (lo, hi) = bounds(outer);
        let net: f64 = rings.iter().enumerate().map(|(k, q)| sign(k) * area(q).abs()).sum();
        let shared = |o: &Outline| -> f64 {
            if o.lo.x >= hi.x || o.hi.x <= lo.x || o.lo.y >= hi.y || o.hi.y <= lo.y {
                return 0.0;
            }
            let of = |k: usize, q: &[V2]| -> f64 {
                o.rings.iter().map(|(s, tris)| sign(k) * s * overlap_area(q, tris).abs()).sum()
            };
            rings.iter().enumerate().map(|(k, q)| of(k, q)).sum()
        };
        let room = rooms.get(&level).into_iter().flatten().find(|(_, o)| net > 0.0 && shared(o) > net * 0.5);
        if let Some((room, o)) = room {
            covers.entry(*room).or_insert((o.space, vec![])).1.push(ent);
        }
    }
    for (room, (space, ents)) in covers {
        c.rel("IFCRELCOVERSSPACES", "space-ceilings", room, &[r(space), list(&ents)]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::ifc::{export_ifc, validate_ifc};
    use ddc_model::{CeilingSpec, LayerSpec, Model, RoomSpec, WallSpec};

    /// 6 x 4 box with a partition at x = 3 and a room on each side; ceilings by x range.
    fn two_rooms(ceilings: &[(f64, f64)]) -> Model {
        let layer = |material: &str, thickness| LayerSpec { material: material.into(), thickness };
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let wall_type = m.add_wall_type("w", &[layer("brick", 0.2)]).unwrap();
        let slab_type = m.add_slab_type("c", &[layer("gypsum", 0.02)]).unwrap();
        let ends = [
            ((0.0, 0.0), (6.0, 0.0)),
            ((6.0, 0.0), (6.0, 4.0)),
            ((6.0, 4.0), (0.0, 4.0)),
            ((0.0, 4.0), (0.0, 0.0)),
            ((3.0, 0.0), (3.0, 4.0)),
        ];
        for (a, b) in ends {
            m.add_wall(&WallSpec { a, b, level, base_offset: 0.0, height: 3.0, wall_type, offset0: None }).unwrap();
        }
        for (number, x) in [("1", 1.5), ("2", 4.5)] {
            let room = RoomSpec { level, name: "R".into(), number: number.into(), point: (x, 2.0), height: 3.0 };
            m.add_room(&room).unwrap();
        }
        for &(x0, x1) in ceilings {
            let outer = vec![(x0, 0.1), (x1, 0.1), (x1, 3.9), (x0, 3.9)];
            m.add_ceiling(&CeilingSpec { level, slab_type, height: 2.7, outer, holes: vec![] }).unwrap();
        }
        m
    }

    /// Entity numbers of a class in file order.
    fn ids(text: &str, class: &str) -> Vec<String> {
        let mark = format!("={class}(");
        text.lines().filter_map(|l| l.split_once(&mark).map(|x| x.0.trim().to_string())).collect()
    }

    fn covers(text: &str) -> Vec<&str> {
        text.lines().filter(|l| l.contains("=IFCRELCOVERSSPACES(")).collect()
    }

    #[test]
    fn a_ceiling_covers_the_room_below_it() {
        // two ceilings in room 1, one in room 2 that runs into the outer wall
        let text = export_ifc(&two_rooms(&[(0.1, 1.5), (1.5, 2.9), (3.1, 6.0)])).unwrap();
        let (rooms, ceil) = (ids(&text, "IFCSPACE"), ids(&text, "IFCCOVERING"));
        assert_eq!((rooms.len(), ceil.len()), (2, 3));
        let rel = covers(&text);
        assert_eq!(rel.len(), 2, "{rel:?}");
        assert!(rel[0].contains(&format!(",{},({},{}))", rooms[0], ceil[0], ceil[1])), "{rel:?}");
        assert!(rel[1].contains(&format!(",{},({}))", rooms[1], ceil[2])), "{rel:?}");
        // the ceilings stay in their storey
        let inside = text.lines().find(|l| l.contains("=IFCRELCONTAINEDINSPATIALSTRUCTURE(")).unwrap();
        assert!(ceil.iter().all(|x| inside.contains(x.as_str())), "{inside}");
        let rep = validate_ifc(text.as_bytes());
        assert!(rep.is_clean(), "{:?}", rep.errors);
    }

    #[test]
    fn a_ceiling_over_two_rooms_alike_names_none() {
        let text = export_ifc(&two_rooms(&[(0.1, 5.9)])).unwrap();
        assert_eq!(ids(&text, "IFCCOVERING").len(), 1);
        assert!(covers(&text).is_empty());
    }
}
