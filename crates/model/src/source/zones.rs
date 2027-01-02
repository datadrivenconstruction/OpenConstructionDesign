// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Rooms against the zones of the source: which zone a room is in is no field of the room, so its
//! base notes the zone the file puts it in. A save over the source does not write zones.

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value as J;

use super::GONE;
use crate::{Error, Model, Snapshots};

/// Base key of the zone the file puts a room in, by the id the zone is linked under, empty for
/// none (ignored by every diff). Absent: imported before the note, nothing is known.
pub const ZONE_HERE: &str = "~zone";

/// The zone a room is in here, by its link to `source` (`#<row>` for a zone without one, empty for
/// none), and its name.
pub fn zone_here(db: &Connection, source: &str, room: i64) -> Result<(String, String), Error> {
    let at = db
        .prepare_cached(
            "SELECT COALESCE((SELECT x.guid FROM ext_ref x WHERE x.source=?1 AND x.kind='zone' AND x.ref=r.zone \
             ORDER BY x.rowid LIMIT 1), '#'||r.zone), z.name \
             FROM zone_room r JOIN zone z ON z.id=r.zone WHERE r.room=?2",
        )?
        .query_row(params![source, room], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(at.unwrap_or_default())
}

/// Puts a room into the zone a conflict has as the file's, or out of all. false: no such zone here.
pub(super) fn take_zone(db: &Connection, snaps: &mut Snapshots, source: &str, room: i64, theirs: &J) -> Result<bool, Error> {
    let link = theirs.get("zone").and_then(J::as_str).unwrap_or_default();
    let zone: Option<i64> = db
        .query_row(
            "SELECT z.id FROM ext_ref e JOIN zone z ON z.id=e.ref WHERE e.source=?1 AND e.guid=?2 AND e.kind='zone'",
            params![source, link],
            |r| r.get(0),
        )
        .optional()?;
    if zone.is_none() && !link.is_empty() {
        return Ok(false);
    }
    snaps.save_over(db, "zone_room", "room", room)?;
    db.execute("DELETE FROM zone_room WHERE room=?1", [room])?;
    if let Some(zone) = zone {
        db.execute("INSERT INTO zone_room(room,zone) VALUES (?1,?2)", params![room, zone])?;
    }
    Ok(true)
}

impl Model {
    /// Rooms put into a zone of `source`, or taken out of one, since it was read. A zone the file
    /// does not have is no zone here: it is told of as a new element.
    pub fn rooms_zoned_anew(&self, source: &str) -> Result<Vec<i64>, Error> {
        let mut st = self.db.prepare(
            "SELECT r.id, e.guid IS NOT NULL, b.vals, \
             (SELECT x.guid FROM zone_room z JOIN ext_ref x ON x.source=?1 AND x.kind='zone' AND x.ref=z.zone \
              WHERE z.room=r.id ORDER BY x.rowid LIMIT 1) \
             FROM room r LEFT JOIN ext_ref e ON e.source=?1 AND e.kind='room' AND e.ref=r.id \
             LEFT JOIN src_base b ON b.source=e.source AND b.guid=e.guid GROUP BY r.id ORDER BY r.id",
        )?;
        let rows = st
            .query_map(params![source], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<Vec<(i64, bool, Option<String>, Option<String>)>, _>>()?;
        let mut out = vec![];
        for (room, linked, vals, here) in rows {
            let vals = vals.map(|v| super::parse_fields(&v)).unwrap_or_default();
            let file = if !linked || vals.contains_key(GONE) {
                String::new()
            } else {
                match vals.get(ZONE_HERE).and_then(J::as_str) {
                    Some(zone) => zone.to_string(),
                    None => continue,
                }
            };
            if here.unwrap_or_default() != file {
                out.push(room);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RoomSpec, ZoneSpec};

    #[test]
    fn a_room_in_another_zone_than_the_file_says_is_listed() {
        let mut m = Model::open(":memory:").unwrap();
        let level = m.add_level("L1", 0.0).unwrap();
        let [a, b, c, old] = [1.0, 2.0, 3.0, 4.0].map(|x| {
            let r = RoomSpec { level, name: "R".into(), number: String::new(), point: (x, 0.0), height: 2.7 };
            m.add_room(&r).unwrap()
        });
        let spec = |rooms: &[i64]| ZoneSpec { name: "Z".into(), rooms: rooms.to_vec() };
        let zone = m.add_zone(&spec(&[a])).unwrap();
        // the file has a in the zone, b and `old` in none and no c; `old` was read before the note
        let link = "INSERT INTO ext_ref(source,guid,kind,ref) VALUES ('s',?1,?2,?3)";
        m.sql().execute(link, ("z", "zone", zone)).unwrap();
        for (guid, room, vals) in [("a", a, "{\"~zone\":\"z\"}".to_string()), ("b", b, "{\"~zone\":\"\"}".into()), ("o", old, "{}".into())] {
            m.sql().execute(link, (guid, "room", room)).unwrap();
            let q = "INSERT INTO src_base(source,guid,kind,vals) VALUES ('s',?1,'room',?2)";
            m.sql().execute(q, (guid, vals)).unwrap();
        }
        assert!(m.rooms_zoned_anew("s").unwrap().is_empty());

        m.update_zone(zone, &spec(&[a, b, c, old])).unwrap();
        assert_eq!(m.rooms_zoned_anew("s").unwrap(), [b, c]);
        assert!(m.rooms_zoned_anew("another file").unwrap().is_empty());
        m.undo().unwrap();
        m.update_zone(zone, &spec(&[c])).unwrap();
        assert_eq!(m.rooms_zoned_anew("s").unwrap(), [a, c]);
        m.undo().unwrap();
        m.add_zone(&spec(&[b])).unwrap();
        assert!(m.rooms_zoned_anew("s").unwrap().is_empty(), "the new zone is told of itself");
        m.delete_zone(zone).unwrap();
        assert_eq!(m.rooms_zoned_anew("s").unwrap(), [a]);
    }
}
