// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The hand of doors and windows in words that do not depend on how a wall was drawn: the jamb
//! that holds the hinges and the room or side the leaf opens into; and the same words read back.

use super::fmt;
use ddc_geom::{v2, V2};
use ddc_model::true_north::{plan_dir, side_dir};
use ddc_model::{Model, Swing};
use serde_json::{json, Value as J};

const SIDES: [&str; 4] = ["north", "south", "east", "west"];
/// A side counts as named when the wall (or its normal) points at least this much that way.
const ALONG: f64 = 0.35;
/// Lines of one answer; the rest is counted.
pub const MOST: usize = 40;

/// What a call asks of one door or window; a half left out stays as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hand {
    pub hinge: Option<String>,
    pub opens_into: Option<String>,
}

impl Hand {
    /// The `hinge` and `opens_into` fields of `o`; None when it has neither.
    pub fn of(o: &J) -> Result<Option<Hand>, String> {
        let word = |k: &str| -> Result<Option<String>, String> {
            match &o[k] {
                J::Null => Ok(None),
                J::String(s) if !s.trim().is_empty() && s.len() <= 100 => Ok(Some(s.trim().to_string())),
                J::Number(n) if k == "opens_into" => Ok(Some(n.to_string())),
                _ => Err(format!("{k} must be a word")),
            }
        };
        let hinge = word("hinge")?.map(|s| s.to_lowercase());
        if let Some(h) = &hinge {
            if !SIDES.contains(&h.as_str()) && h != "start" && h != "end" {
                return Err(format!("hinge is north, south, east or west (the jamb that side of the opening), or start or end of the wall, not {}", fmt::text(h)));
            }
        }
        let opens_into = word("opens_into")?;
        Ok((hinge.is_some() || opens_into.is_some()).then_some(Hand { hinge, opens_into }))
    }
}

struct Room {
    id: i64,
    level: i64,
    name: String,
    number: String,
    rings: Vec<Vec<(f64, f64)>>,
}

impl Room {
    fn said(&self) -> String {
        let s = format!("{} {}", self.number, self.name);
        match s.trim() {
            "" => format!("room:{}", self.id),
            s => fmt::text(s),
        }
    }

    fn named(&self, word: &str) -> bool {
        word.strip_prefix("room:").is_some_and(|n| n.parse() == Ok(self.id))
            || (!self.number.is_empty() && self.number == word)
            || self.name.to_lowercase() == word.to_lowercase()
            || self.said().to_lowercase() == word.to_lowercase()
    }
}

/// The rooms and the north of a model, read once for a batch of openings.
pub struct Site {
    rooms: Vec<Room>,
    north: f64,
}

/// An opening in its wall: middle of the axis, unit direction there, wall thickness.
struct Frame {
    level: i64,
    kind: String,
    mid: V2,
    u: V2,
    thick: f64,
}

impl Frame {
    fn left(&self) -> V2 {
        v2(-self.u.y, self.u.x)
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn site(m: &Model) -> Result<Site, String> {
    let mut st = m.sql().prepare("SELECT id, level, name, number FROM room ORDER BY id").map_err(err)?;
    let rows: Vec<(i64, i64, String, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(err)?
        .collect::<Result<_, _>>()
        .map_err(err)?;
    let mut rooms = vec![];
    for (id, level, name, number) in rows {
        let rings = m.room_quantities(id).map_err(err)?.map(|q| q.rings).unwrap_or_default();
        rooms.push(Room { id, level, name, number, rings });
    }
    Ok(Site { rooms, north: m.true_north_deg() })
}

fn frame(m: &Model, id: i64) -> Result<Frame, String> {
    let q = "SELECT o.along, o.width, o.kind, w.level, w.ax, w.ay, w.bx, w.by, w.bulge, \
             COALESCE((SELECT SUM(thickness) FROM wall_type_layer WHERE wtype=w.wtype),0) \
             FROM opening o JOIN wall w ON w.id=o.wall WHERE o.id=?1";
    let (along, width, kind, level, a, b, bulge, thick) = m
        .sql()
        .query_row(q, [id], |r| {
            let n = |i: usize| r.get::<_, f64>(i);
            Ok((n(0)?, n(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, v2(n(4)?, n(5)?), v2(n(6)?, n(7)?), n(8)?, n(9)?))
        })
        .map_err(|_| format!("no door or window {id}"))?;
    let s = along + width / 2.0;
    let (mid, u) = match ddc_geom::arc::ArcAxis::new(a, b, bulge, ddc_geom::Tol::default()) {
        Ok(arc) if bulge != 0.0 => (arc.point_at(s), arc.tangent_at(s)),
        _ => {
            let u = (b - a) * (1.0 / (b - a).len().max(1e-9));
            (a + u * s, u)
        }
    };
    Ok(Frame { level, kind: kind.to_lowercase(), mid, u, thick })
}

impl Site {
    fn dir(&self, side: &str) -> Option<V2> {
        let p = plan_dir(self.north, side_dir(side)?);
        Some(v2(p.0, p.1))
    }

    fn side_of(&self, d: V2) -> &'static str {
        let dot = |s: &str| self.dir(s).map_or(f64::MIN, |v| v.x * d.x + v.y * d.y);
        SIDES.iter().copied().fold("north", |best, s| if dot(s) > dot(best) + 1e-9 { s } else { best })
    }

    /// The room beside the opening: `sign` 1 left of the wall, -1 right of it.
    fn beside(&self, f: &Frame, sign: f64) -> Option<&Room> {
        let p = f.mid + f.left() * (sign * (f.thick + 0.1));
        self.rooms.iter().find(|r| r.level == f.level && super::qspatial::inside_ring(&r.rings, p.x, p.y))
    }

    /// Whether `v` of the wall goes toward the side `word`; an error names the sides it does run.
    fn toward(&self, v: V2, word: &str, what: &str) -> Result<bool, String> {
        let d = self.dir(word).map_or(0.0, |w| w.x * v.x + w.y * v.y);
        if d.abs() < ALONG {
            return Err(format!("{what} {word} does not fit this wall: give {} or {}", self.side_of(v), self.side_of(v * -1.0)));
        }
        Ok(d > 0.0)
    }
}

/// The swing `hand` asks of opening `id`, whose swing is `now`.
pub fn swing_of(m: &Model, site: &Site, id: i64, hand: &Hand, now: Swing) -> Result<Swing, String> {
    let f = frame(m, id)?;
    let mut s = now;
    match hand.hinge.as_deref() {
        None => {}
        Some("start") => s.hinge = false,
        Some("end") => s.hinge = true,
        Some(w) => s.hinge = site.toward(f.u, w, "hinge")?,
    }
    let Some(into) = hand.opens_into.as_deref() else { return Ok(s) };
    let word = into.to_lowercase();
    let (l, r) = (site.beside(&f, 1.0), site.beside(&f, -1.0));
    if SIDES.contains(&word.as_str()) {
        s.side = !site.toward(f.left(), &word, "opens_into")?;
    } else if word == "outside" {
        s.side = match (l, r) {
            (None, Some(_)) => false,
            (Some(_), None) => true,
            _ => return Err(format!("opens_into outside: there is not exactly one side without a room here; give {} or {}", site.side_of(f.left()), site.side_of(f.left() * -1.0))),
        };
    } else {
        s.side = match (l.filter(|x| x.named(&word)), r.filter(|x| x.named(&word))) {
            (Some(_), _) => false,
            (_, Some(_)) => true,
            _ => {
                let at: Vec<String> = [l, r].iter().flatten().map(|x| x.said()).collect();
                let at = if at.is_empty() { "no room yet: create the rooms first or give a side".to_string() } else { at.join(", ") };
                return Err(format!("opens_into {}: that room is not beside this opening; beside it: {at}", fmt::text(into)));
            }
        };
    }
    Ok(s)
}

/// "opens north into 105 Bedroom, hinge west"; None for an empty opening.
pub fn words(m: &Model, site: &Site, id: i64) -> Option<String> {
    let f = frame(m, id).ok()?;
    if f.kind == crate::opening_tool::Kind::Void.model_name().to_lowercase() {
        return None;
    }
    let s = m.opening_swing(id).ok()?;
    let (sign, other) = if s.side { (-1.0, 1.0) } else { (1.0, -1.0) };
    let to = site.side_of(f.left() * sign);
    let into = match (site.beside(&f, sign), site.beside(&f, other)) {
        (Some(r), _) => format!(" into {}", r.said()),
        (None, Some(_)) => " outside".to_string(),
        (None, None) => String::new(),
    };
    let hinge = site.side_of(if s.hinge { f.u } else { f.u * -1.0 });
    Some(format!("opens {to}{into}, hinge {hinge}"))
}

/// Every door and window of the model: id, level, whether it is a door.
pub fn openings(m: &Model) -> Vec<(i64, i64, bool)> {
    fn read(m: &Model) -> rusqlite::Result<Vec<(i64, i64, bool)>> {
        let q = "SELECT o.id, w.level, lower(o.kind) LIKE '%door%' FROM opening o JOIN wall w ON w.id=o.wall ORDER BY o.id";
        let mut st = m.sql().prepare(q)?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect();
        rows
    }
    read(m).unwrap_or_default()
}

/// One line per opening of `ids`: "door:12 opens north into 105 Bedroom, hinge west".
pub fn lines(m: &Model, ids: &[(i64, bool)]) -> Vec<String> {
    let Ok(site) = site(m) else { return vec![] };
    let line = |&(id, door): &(i64, bool)| {
        let cat = if door { "door" } else { "window" };
        words(m, &site, id).map(|w| format!("{cat}:{id} {w}"))
    };
    let mut out: Vec<String> = ids.iter().take(MOST).filter_map(line).collect();
    if ids.len() > MOST {
        out.push(format!("{} more: check_layout with inventory lists them", ids.len() - MOST));
    }
    out
}

/// The reply with a `hands` list for the doors added since `before`.
pub(super) fn report_new(m: &Model, before: &[(i64, i64, bool)], done: super::session::Done) -> super::session::Done {
    let old: std::collections::BTreeSet<i64> = before.iter().map(|x| x.0).collect();
    let new: Vec<(i64, bool)> = openings(m).into_iter().filter(|x| x.2 && !old.contains(&x.0)).map(|x| (x.0, true)).collect();
    with_hands(done, &lines(m, &new))
}

pub(super) fn with_hands(mut done: super::session::Done, lines: &[String]) -> super::session::Done {
    if lines.is_empty() {
        return done;
    }
    let list = json!(lines).to_string();
    let body = done.reply.text.trim_end().to_string();
    let object = serde_json::from_str::<J>(&body).is_ok_and(|v| v.is_object());
    done.reply.text = match body.strip_suffix('}') {
        Some(head) if object => {
            let sep = if head.trim_end().ends_with('{') { "" } else { "," };
            format!("{head}{sep}\"hands\":{list}}}")
        }
        _ => format!("{}\nhands: {list}", done.reply.text),
    };
    done
}
