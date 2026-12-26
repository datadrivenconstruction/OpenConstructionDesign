// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The hand of doors and windows in words that do not depend on how a wall was drawn: the jamb
//! that holds the hinges and the room or side the leaf opens into; and the same words read back.

use super::fmt;
use ddc_geom::V2;
use ddc_model::{HandSite, Model, Swing, HAND_SIDES};
use serde_json::{json, Value as J};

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
            if !HAND_SIDES.contains(&h.as_str()) && h != "start" && h != "end" {
                return Err(format!("hinge is north, south, east or west (the jamb that side of the opening), or start or end of the wall, not {}", fmt::text(h)));
            }
        }
        let opens_into = word("opens_into")?;
        Ok((hinge.is_some() || opens_into.is_some()).then_some(Hand { hinge, opens_into }))
    }
}

struct Room {
    id: i64,
    name: String,
    number: String,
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
            || (!self.number.is_empty() && self.number.to_lowercase() == word)
            || self.name.to_lowercase() == word
            || self.said().to_lowercase() == word
    }
}

/// The geometry of the model's rooms and their names, read once for a batch of openings.
pub struct Site {
    geo: HandSite,
    rooms: std::collections::BTreeMap<i64, Room>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub fn site(m: &Model) -> Result<Site, String> {
    let mut st = m.sql().prepare("SELECT id, name, number FROM room").map_err(err)?;
    let rooms = st
        .query_map([], |r| Ok((r.get(0)?, Room { id: r.get(0)?, name: r.get(1)?, number: r.get(2)? })))
        .map_err(err)?
        .collect::<Result<_, _>>()
        .map_err(err)?;
    Ok(Site { geo: m.hand_site().map_err(err)?, rooms })
}

impl Site {
    /// Whether `v` of the wall goes toward the side `word`; an error names the sides it does run.
    fn toward(&self, v: V2, word: &str, what: &str) -> Result<bool, String> {
        let d = self.geo.dir(word).map_or(0.0, |w| w.x * v.x + w.y * v.y);
        if d.abs() < ALONG {
            return Err(format!("{what} {word} does not fit this wall: give {} or {}", self.geo.side_of(v), self.geo.side_of(v * -1.0)));
        }
        Ok(d > 0.0)
    }
}

/// The swing `hand` asks of opening `id`, whose swing is `now`.
pub fn swing_of(m: &Model, site: &Site, id: i64, hand: &Hand, now: Swing) -> Result<Swing, String> {
    let f = m.opening_frame(id).map_err(err)?;
    let mut s = now;
    match hand.hinge.as_deref() {
        None => {}
        Some("start") => s.hinge = false,
        Some("end") => s.hinge = true,
        Some(w) => s.hinge = site.toward(f.along, w, "hinge")?,
    }
    let Some(into) = hand.opens_into.as_deref() else { return Ok(s) };
    let word = into.to_lowercase();
    let room = |sign: f64| site.geo.beside(&f, sign).and_then(|id| site.rooms.get(&id));
    let (l, r) = (room(1.0), room(-1.0));
    let sides = || format!("{} or {}", site.geo.side_of(f.left()), site.geo.side_of(f.left() * -1.0));
    if HAND_SIDES.contains(&word.as_str()) {
        s.side = !site.toward(f.left(), &word, "opens_into")?;
    } else if word == "outside" {
        s.side = match (l, r) {
            (None, Some(_)) => false,
            (Some(_), None) => true,
            _ => return Err(format!("opens_into outside: there is not exactly one side without a room here; give {}", sides())),
        };
    } else {
        s.side = match (l.filter(|x| x.named(&word)), r.filter(|x| x.named(&word))) {
            (Some(a), Some(b)) => {
                let (to_a, to_b) = (site.geo.side_of(f.left()), site.geo.side_of(f.left() * -1.0));
                return Err(format!("opens_into {}: it names both sides of this opening, {} to the {to_a} and {} to the {to_b}; give {}", fmt::text(into), a.said(), b.said(), sides()));
            }
            (Some(_), None) => false,
            (_, Some(_)) => true,
            _ => {
                let at: Vec<String> = [l, r].iter().flatten().map(|x| x.said()).collect();
                let at = if at.is_empty() { format!("no room yet: create the rooms first or give {}", sides()) } else { at.join(", ") };
                return Err(format!("opens_into {}: that room is not beside this opening; beside it: {at}", fmt::text(into)));
            }
        };
    }
    Ok(s)
}

/// Whether `word` names the rooms on both sides of opening `id`, so that it picks neither.
pub fn fits_both(m: &Model, site: &Site, id: i64, word: &str) -> bool {
    let Ok(f) = m.opening_frame(id) else { return false };
    let word = word.to_lowercase();
    let named = |sign: f64| site.geo.beside(&f, sign).and_then(|id| site.rooms.get(&id)).is_some_and(|r| r.named(&word));
    named(1.0) && named(-1.0)
}

/// "opens north into 105 Bedroom, hinge west"; None for an empty opening.
pub fn words(m: &Model, site: &Site, id: i64) -> Option<String> {
    let h = m.opening_hand(&site.geo, id).ok()??;
    let into = match (h.to_room.and_then(|r| site.rooms.get(&r)), h.from_room) {
        (Some(r), _) => format!(" into {}", r.said()),
        (None, Some(_)) => " outside".to_string(),
        (None, None) => String::new(),
    };
    Some(format!("opens {}{into}, hinge {}", h.opens, h.hinge))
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
