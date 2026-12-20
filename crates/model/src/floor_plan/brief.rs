// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What is asked: rooms, outline, storeys. Read strictly, every problem named at once.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};

use super::arrange::{FLAT, SPARE};

/// Default area tolerance.
pub const TOLERANCE: f64 = 0.1;
pub const MOST_STOREYS: usize = 12;
/// Rooms of one storey.
pub const MOST_ROOMS: usize = 60;
const STOREY_H: f64 = 3.0;

/// Use, needs a window, wet, least side in metres.
const USES: [(&str, bool, bool, f64); 22] = [
    ("living", true, false, 3.2),
    ("bedroom", true, false, 2.6),
    ("kitchen", true, true, 2.1),
    ("dining", true, false, 2.6),
    ("bath", false, true, 1.7),
    ("wc", false, true, 1.4),
    ("storage", false, false, 1.2),
    ("technical", false, false, 1.5),
    ("office", true, false, 2.4),
    ("meeting", true, false, 2.8),
    ("classroom", true, false, 5.0),
    ("lab", true, false, 3.0),
    ("staff", true, false, 2.6),
    ("lobby", false, false, 2.8),
    ("hall", false, false, 2.0),
    ("ward", true, false, 2.8),
    ("gym", true, false, 8.0),
    ("retail", true, false, 3.5),
    ("workshop", true, false, 4.0),
    ("parking", false, false, 5.0),
    ("room", true, false, 2.6),
    (FLAT, true, false, 5.0),
];

/// A room as the arrangement takes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Req {
    pub name: String,
    pub kind: String,
    pub area: f64,
    pub day: bool,
    pub wet: bool,
    pub side: f64,
    /// Reached through this room and standing in its corner.
    pub host: Option<String>,
    /// A door of its own to these.
    pub link: Vec<String>,
    pub near: Vec<String>,
    /// Rooms of a flat.
    pub rooms: Vec<Req>,
    /// Its size was asked for in a correction: the other rooms give way.
    pub firm: bool,
}

impl Req {
    pub fn spare(name: String, area: f64) -> Req {
        Req { name, kind: SPARE.into(), area, side: 1.5, ..Req::default() }
    }
}

/// Storeys a room stands on, 0 the lowest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum On {
    One(usize),
    Many(Vec<usize>),
    /// "each".
    Each(String),
}

fn one() -> usize {
    1
}
fn is_one(n: &usize) -> bool {
    *n == 1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BriefRoom {
    pub name: String,
    #[serde(default, rename = "use", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// m²
    pub area: f64,
    /// So many rooms, named "name 1", "name 2".
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storey: Option<On>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daylight: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wet: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_side: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub near: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub link: Vec<String>,
    /// Entered from this room only: a bath of a bedroom.
    #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
    pub within: Option<String>,
    /// Rooms of a flat, laid out inside it around its own hall.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rooms: Vec<BriefRoom>,
}

/// An outline edge without windows on some storeys: a party wall, a slope against the wall.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blind {
    pub edge: usize,
    /// All storeys when empty.
    #[serde(default)]
    pub storeys: Vec<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Brief {
    pub rooms: Vec<BriefRoom>,
    /// Corners [x, y] or [x, y, bend], metres; bend: how far the edge to the next corner bulges
    /// outward. Empty: a bar as long as the rooms need.
    pub outline: Vec<Vec<f64>>,
    pub storeys: Option<usize>,
    /// Level names, lowest first.
    pub levels: Vec<String>,
    pub storey_height: Option<f64>,
    pub corridor: Option<f64>,
    pub tolerance: Option<f64>,
    /// Column spacing along the wings.
    pub grid: Option<f64>,
    pub columns: Option<bool>,
    pub stairs: Option<usize>,
    pub lift: Option<bool>,
    /// Outline edge the entrance is wanted on.
    pub front: Option<usize>,
    pub blind: Vec<Blind>,
    pub roof: Option<String>,
}

fn name_of(r: &BriefRoom, i: usize) -> String {
    if r.count == 1 {
        r.name.trim().to_string()
    } else {
        format!("{} {}", r.name.trim(), i + 1)
    }
}

/// The full name room `i` of entry `r` means by `n`: numbered rooms of equal count pair up one to
/// one, else all go to the first.
fn meant(list: &[BriefRoom], r: &BriefRoom, i: usize, n: &str) -> Option<String> {
    let n = n.trim();
    if let Some(x) = list.iter().find(|x| x.name.trim() == n) {
        return Some(name_of(x, if x.count == r.count { i } else { 0 }));
    }
    list.iter().any(|x| (0..x.count.min(100)).any(|q| name_of(x, q) == n)).then(|| n.to_string())
}

/// The rooms of `list` one by one with their storeys, references by full name.
fn one_by_one(list: &[BriefRoom], path: &str, bad: &mut Vec<String>) -> Vec<(Req, Option<On>)> {
    let mut out: Vec<(Req, Option<On>)> = vec![];
    for (j, r) in list.iter().enumerate() {
        let at = format!("{path}[{j}]");
        if r.name.trim().is_empty() || r.name.chars().count() > 60 {
            bad.push(format!("{at}.name: needs 1..=60 characters"));
        }
        if !(1.0..=5000.0).contains(&r.area) {
            bad.push(format!("{at}.area: needs 1..=5000 m2"));
            continue;
        }
        if !(1..=100).contains(&r.count) {
            bad.push(format!("{at}.count: needs 1..=100"));
            continue;
        }
        let most = if path == "rooms" { MOST_ROOMS * MOST_STOREYS } else { MOST_ROOMS / 2 };
        if out.len() + r.count > most {
            bad.push(format!("{path}: more than {most} rooms"));
            break;
        }
        if matches!(&r.storey, Some(On::Many(v)) if v.is_empty()) {
            bad.push(format!("{at}.storey: the list is empty; leave storey out to let the room be spread"));
        }
        if let Some(On::Each(w)) = &r.storey {
            if w.trim() != "each" && w.trim() != "all" {
                bad.push(format!("{at}.storey: needs a number, a list of numbers or each"));
            }
        }
        let kind = r.kind.as_deref().unwrap_or(if r.rooms.is_empty() { "room" } else { FLAT }).trim().to_lowercase();
        let Some(&(_, day, wet, side)) = USES.iter().find(|u| u.0 == kind) else {
            let all: Vec<&str> = USES.iter().map(|u| u.0).collect();
            bad.push(format!("{at}.use: {kind:?} is none of {}", all.join(", ")));
            continue;
        };
        for n in r.near.iter().chain(&r.link).chain(&r.within) {
            if meant(list, r, 0, n).is_none() {
                bad.push(format!("{at}: no room {n:?} in the list"));
            }
        }
        let inner: Vec<Req> = one_by_one(&r.rooms, &format!("{at}.rooms"), bad).into_iter().map(|x| x.0).collect();
        let sum: f64 = inner.iter().map(|x| x.area).sum();
        if sum > r.area * 0.97 {
            bad.push(format!("{at}.rooms: {sum:.1} m2 of rooms leave no hall in {:.1} m2", r.area));
        }
        for i in 0..r.count {
            let full = |v: &[String]| v.iter().filter_map(|n| meant(list, r, i, n)).collect::<Vec<_>>();
            let req = Req {
                name: name_of(r, i),
                kind: kind.clone(),
                area: r.area,
                day: r.daylight.unwrap_or(day),
                wet: r.wet.unwrap_or(wet),
                side: r.min_side.unwrap_or(side).min(r.area.sqrt() * 0.95),
                host: r.within.as_ref().and_then(|n| meant(list, r, i, n)),
                link: full(&r.link),
                near: full(&r.near),
                rooms: inner.clone(),
                firm: false,
            };
            out.push((req, r.storey.clone()));
        }
    }
    out
}

impl Brief {
    /// Circulation is planned, not asked: such rooms leave the list. Returns their names.
    pub fn drop_circulation(&mut self) -> Vec<String> {
        let circulation = |r: &BriefRoom| matches!(r.kind.as_deref().map(str::trim), Some("corridor" | "stair" | "lift"));
        let gone: Vec<String> = self.rooms.iter().filter(|r| circulation(r)).map(|r| r.name.trim().to_string()).collect();
        self.rooms.retain(|r| !circulation(r));
        for n in &gone {
            self.forget(n);
        }
        gone
    }

    fn forget(&mut self, n: &str) {
        for r in &mut self.rooms {
            r.near.retain(|x| x.trim() != n);
            r.link.retain(|x| x.trim() != n);
            if r.within.as_ref().is_some_and(|x| x.trim() == n) {
                r.within = None;
            }
        }
    }

    fn has(&self, kind: &str) -> bool {
        self.rooms.iter().any(|r| r.kind.as_deref() == Some(kind))
    }

    /// A home: rooms to live in and no flats.
    pub(super) fn home(&self) -> bool {
        self.has("living") && !self.has(FLAT) && self.rooms.iter().all(|r| r.rooms.is_empty())
    }

    pub(super) fn corridor_width(&self) -> f64 {
        self.corridor.unwrap_or(if self.home() {
            1.3
        } else if self.has("classroom") || self.has("ward") {
            2.2
        } else {
            1.8
        })
    }

    pub(super) fn height(&self) -> f64 {
        self.storey_height.unwrap_or(STOREY_H)
    }

    pub(super) fn tol(&self) -> f64 {
        self.tolerance.unwrap_or(TOLERANCE)
    }

    pub(super) fn ring(&self) -> Vec<[f64; 3]> {
        self.outline.iter().map(|p| [p[0], p[1], p.get(2).copied().unwrap_or(0.0)]).collect()
    }

    /// Everything wrong with the brief but its rooms.
    fn problems(&self, bad: &mut Vec<String>) {
        let nums = [
            ("storey_height", self.storey_height, 2.4, 8.0),
            ("corridor", self.corridor, 0.9, 6.0),
            ("tolerance", self.tolerance, 0.02, 0.3),
            ("grid", self.grid, 3.0, 12.0),
            ("stairs", self.stairs.map(|s| s as f64), 0.0, 2.0),
        ];
        for (k, v, lo, hi) in nums {
            if v.is_some_and(|v| !(lo..=hi).contains(&v)) {
                bad.push(format!("{k}: needs {lo}..={hi}"));
            }
        }
        if self.roof.as_deref().is_some_and(|r| !matches!(r, "flat" | "gable" | "hip")) {
            bad.push("roof: needs flat, gable or hip".into());
        }
        if self.outline.is_empty() {
            return;
        }
        let m = self.outline.len();
        let ok = |p: &Vec<f64>| (2..=3).contains(&p.len()) && p.iter().all(|v| v.is_finite() && v.abs() < 1e5);
        if !(3..=64).contains(&m) || !self.outline.iter().all(ok) {
            bad.push("outline: needs 3..=64 corners [x, y] or [x, y, bend] in metres".into());
            return;
        }
        let v: Vec<_> = self.outline.iter().map(|p| ddc_geom::math::v2(p[0], p[1])).collect();
        if let Err(e) = ddc_geom::poly::simple_ring(&v, 1e-6) {
            bad.push(format!("outline: {e}"));
        }
        for i in 0..m {
            let (p, q) = (&self.outline[i], &self.outline[(i + 1) % m]);
            if p.get(2).is_some_and(|h| h.abs() > 0.5 * super::fm::hypot(p[0] - q[0], p[1] - q[1])) {
                bad.push(format!("outline[{i}]: the bend is more than half a circle"));
            }
        }
        if let Some(e) = self.front.iter().chain(self.blind.iter().map(|b| &b.edge)).find(|e| **e >= m) {
            bad.push(format!("front, blind: edge {e} is none of 0..={}", m - 1));
        }
    }

    /// Rooms per storey, or everything wrong with the brief.
    pub(super) fn expand(&self) -> Result<Vec<Vec<Req>>, String> {
        if self.rooms.is_empty() {
            return Err("rooms: needs at least one room with name, use and area".into());
        }
        let mut bad = vec![];
        let all = one_by_one(&self.rooms, "rooms", &mut bad);
        self.problems(&mut bad);
        let last = |o: &Option<On>| match o {
            Some(On::One(k)) => *k,
            Some(On::Many(v)) => v.iter().copied().max().unwrap_or(0),
            _ => 0,
        };
        let top = all.iter().map(|r| last(&r.1)).max().unwrap_or(0);
        let n = self.storeys.unwrap_or(top + 1);
        if !(1..=MOST_STOREYS).contains(&n) || top >= n {
            bad.push(format!("storeys: {n} with rooms up to storey {top}; needs {}..={MOST_STOREYS}", top + 1));
        }
        if !bad.is_empty() {
            bad.truncate(12);
            return Err(bad.join("; "));
        }
        let mut out: Vec<Vec<Req>> = vec![vec![]; n];
        let mut free = vec![];
        for (r, on) in all {
            match on {
                None => free.push(r),
                Some(On::One(k)) => out[k].push(r),
                Some(On::Many(v)) => v.iter().for_each(|k| out[*k].push(r.clone())),
                Some(On::Each(_)) => out.iter_mut().for_each(|s| s.push(r.clone())),
            }
        }
        // public rooms low, the rest fills the storeys evenly; a hosted room goes with its host
        let rank = |k: &str| match k {
            "lobby" => 0,
            "retail" | "gym" | "dining" | "hall" | "workshop" | "parking" | "living" | "kitchen" => 1,
            _ => 2,
        };
        free.sort_by_key(|r: &Req| rank(&r.kind));
        let (hosted, free): (Vec<Req>, Vec<Req>) = free.into_iter().partition(|r| r.host.is_some());
        let sum = |v: &[Req]| v.iter().map(|r| r.area).sum::<f64>();
        let mean = (sum(&hosted) + sum(&free) + out.iter().map(|s| sum(s)).sum::<f64>()) / n as f64;
        let mut k = 0;
        for r in free {
            while k + 1 < n && sum(&out[k]) + r.area / 2.0 > mean {
                k += 1;
            }
            out[k].push(r);
        }
        for r in hosted {
            let k = out.iter().position(|s| s.iter().any(|x| Some(&x.name) == r.host.as_ref())).unwrap_or(0);
            out[k].push(r);
        }
        for (k, s) in out.iter().enumerate() {
            if s.len() > MOST_ROOMS {
                return Err(format!("storey {k}: {} rooms, at most {MOST_ROOMS} on one", s.len()));
            }
            for (i, r) in s.iter().enumerate() {
                if s[..i].iter().any(|x| x.name == r.name) {
                    return Err(format!("storey {k}: two rooms are called {:?}", r.name));
                }
            }
        }
        Ok(out)
    }

    /// Can `other` be reached from this brief by moving rooms inside the same building.
    pub fn same_shell(&self, other: &Brief) -> bool {
        let shell = |b: &Brief| Brief { rooms: vec![], tolerance: None, levels: vec![], roof: None, columns: None, ..b.clone() };
        shell(self) == shell(other) && self.corridor_width() == other.corridor_width() && self.home() == other.home()
    }

    /// Changes to single rooms: an entry with a known name sets the fields it gives, a new name
    /// adds a room, `remove` takes rooms out. A numbered room can be changed on its own.
    pub fn change(&mut self, rooms: &[J], remove: &[String]) -> Result<(), String> {
        for c in rooms {
            let n = c["name"].as_str().unwrap_or("").trim();
            if n.is_empty() {
                return Err("rooms: every change needs the room's name".into());
            }
            self.single_out(n);
        }
        for n in remove {
            let n = n.trim();
            self.single_out(n);
            if !self.rooms.iter().any(|r| r.name.trim() == n) {
                return Err(format!("remove: no room {n:?} in the plan"));
            }
            self.rooms.retain(|r| r.name.trim() != n);
            self.forget(n);
        }
        for c in rooms {
            let n = c["name"].as_str().unwrap_or("").trim();
            let old = self.rooms.iter().position(|r| r.name.trim() == n);
            let mut v = match old {
                Some(j) => serde_json::to_value(&self.rooms[j]).map_err(|e| e.to_string())?,
                None => json!({}),
            };
            for (k, x) in c.as_object().into_iter().flatten() {
                v[k.as_str()] = x.clone();
            }
            let r: BriefRoom = serde_json::from_value(v).map_err(|e| format!("rooms {n:?}: {e}"))?;
            match old {
                Some(j) => self.rooms[j] = r,
                None => self.rooms.push(r),
            }
        }
        Ok(())
    }

    /// Gives a numbered room like "Office 3" an entry of its own.
    fn single_out(&mut self, n: &str) {
        if self.rooms.iter().any(|r| r.name.trim() == n) {
            return;
        }
        let of = self.rooms.iter().position(|r| r.count > 1 && (0..r.count.min(100)).any(|i| name_of(r, i) == n));
        let Some(j) = of else { return };
        let list = self.rooms.clone();
        let (name, count) = (list[j].name.trim().to_string(), list[j].count);
        let mut out = vec![];
        for (i, r) in list.iter().enumerate() {
            let refers = r.near.iter().chain(&r.link).chain(&r.within).any(|x| x.trim() == name);
            // entries that pair up with it number by number are written out too
            let apart = i == j || (refers && r.count == count);
            for q in 0..if apart { r.count } else { 1 } {
                let mut s = r.clone();
                if apart {
                    s.name = name_of(r, q);
                    s.count = 1;
                }
                for x in s.near.iter_mut().chain(&mut s.link).chain(&mut s.within) {
                    if x.trim() == name || apart {
                        *x = meant(&list, r, q, x).unwrap_or_else(|| x.clone());
                    }
                }
                out.push(s);
            }
        }
        self.rooms = out;
    }
}
