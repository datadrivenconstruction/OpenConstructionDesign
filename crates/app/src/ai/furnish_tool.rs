// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Room-aware placement for `place_fixtures`: `fill` lays one family out on an even grid in the
//! rooms of a level (sprinklers, lights, diffusers), `furnish` sets library furniture by room
//! use (the fit-out rules of `ddc_gen::project::fit_room`), a meeting table for a number of
//! seats, or a row of named families along one wall. Both
//! answer with the items `place_fixtures` places, so hosting, Apply and undo stay one path.

use super::fam_find::Known;
use ddc_gen::project::fit_room::{fit_room, Dwellings, RoomOpening, RoomSpace};
use ddc_gen::project::{kinds, room_air, RoomKind};
use ddc_geom::component::Hosting;
use ddc_model::true_north::{plan_dir, side_dir};
use ddc_model::Model;
use serde_json::{json, Value as J};
use std::f64::consts::PI;

type P = (f64, f64);

/// A room of a level, or an area its walls close when it has no rooms: inner wall faces.
#[derive(Clone, Debug)]
pub struct Area {
    /// The room; `None` for an area without one.
    pub room: Option<i64>,
    pub label: String,
    pub name: String,
    pub outer: Vec<P>,
    pub holes: Vec<Vec<P>>,
    pub area: f64,
    /// Room height to the ceiling, m.
    pub height: Option<f64>,
}

/// One placement: family, type, plan point, rotation in degrees.
#[derive(Clone, Debug, PartialEq)]
pub struct Put {
    pub family: String,
    pub ty: String,
    pub at: P,
    pub rot_deg: f64,
    /// Where a wall-hung piece faces: its wall runs across this way.
    pub facing: Option<P>,
    /// Height above the level where no ceiling holds it.
    pub free_z: Option<f64>,
    /// Air the piece carries, m3/h.
    pub flow: Option<f64>,
    /// How far a piece that can hang (`Drop`) hangs below its point, m.
    pub drop: Option<f64>,
}

impl Put {
    pub fn item(&self) -> J {
        let r = |v: f64| (v * 1000.0).round() / 1000.0;
        let mut o = json!({"family": self.family, "type": self.ty, "at": [r(self.at.0), r(self.at.1)], "rotation_deg": r(self.rot_deg)});
        if let Some(f) = self.facing {
            o["facing"] = json!([f.0, f.1]);
        }
        if let Some(z) = self.free_z {
            o["free_z"] = json!(r(z));
        }
        if let Some(q) = self.flow {
            o["flow"] = json!(q);
        }
        if let Some(d) = self.drop {
            o["drop"] = json!(r(d));
        }
        o
    }
}

/// What one room got, or why it got nothing.
#[derive(Clone, Debug, Default)]
pub struct RoomNote {
    pub room: String,
    pub placed: usize,
    pub note: Option<String>,
}

impl RoomNote {
    pub fn json(&self) -> J {
        let mut o = json!({"room": self.room, "placed": self.placed});
        if let Some(n) = &self.note {
            o["note"] = json!(n);
        }
        o
    }
}

/// Furniture sets by room use and the words of room names that pick them.
pub const SETS: &[&str] = &["office", "meeting", "kitchen", "bedroom", "living"];
const SET_WORDS: &[(&str, &[&str])] = &[
    (
        "meeting",
        &[
            "meeting",
            "conference",
            "board",
            "besprech",
            "konferenz",
            "réunion",
            "reunion",
            "reunión",
            "sala de juntas",
        ],
    ),
    (
        "kitchen",
        &[
            "kitchen", "pantry", "küche", "kueche", "cuisine", "cocina", "cucina", "keuken",
        ],
    ),
    (
        "bedroom",
        &[
            "bedroom",
            "bed room",
            "schlafzimmer",
            "chambre",
            "dormitorio",
            "camera da letto",
            "slaapkamer",
        ],
    ),
    (
        "living",
        &[
            "living",
            "lounge",
            "wohnzimmer",
            "salon",
            "séjour",
            "sejour",
            "sala de estar",
            "soggiorno",
            "woonkamer",
        ],
    ),
    (
        "office",
        &[
            "office", "workroom", "study", "büro", "buero", "bureau", "oficina", "ufficio",
            "kantoor",
        ],
    ),
];

/// The set a room name asks for, if any word of it is known.
pub fn set_of_name(name: &str) -> Option<&'static str> {
    let low = name.to_lowercase();
    SET_WORDS
        .iter()
        .find(|(_, ws)| ws.iter().any(|w| low.contains(w)))
        .map(|(s, _)| *s)
}

/// Grid density defaults by family: plan area served by one item, m².
pub fn default_area_per_item(family: &str) -> f64 {
    let low = family.to_lowercase();
    if low.contains("sprinkler") {
        12.0
    } else if low.contains("light") {
        6.0
    } else if low.contains("diffuser") {
        10.0
    } else if low.contains("grille") || low.contains("exhaust") {
        15.0
    } else {
        9.0
    }
}

// ---------- geometry ----------

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn len(a: P) -> f64 {
    a.0.hypot(a.1)
}
fn rot(p: P, ang: f64) -> P {
    let (s, c) = ang.sin_cos();
    (p.0 * c - p.1 * s, p.0 * s + p.1 * c)
}

fn seg_dist(p: P, a: P, b: P) -> f64 {
    let ab = sub(b, a);
    let l2 = ab.0 * ab.0 + ab.1 * ab.1;
    let t = if l2 < 1e-12 {
        0.0
    } else {
        (((p.0 - a.0) * ab.0 + (p.1 - a.1) * ab.1) / l2).clamp(0.0, 1.0)
    };
    len(sub(p, (a.0 + ab.0 * t, a.1 + ab.1 * t)))
}

fn in_ring(p: P, ring: &[P]) -> bool {
    let mut inside = false;
    let n = ring.len();
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
    }
    inside
}

fn edges(a: &Area) -> impl Iterator<Item = (P, P)> + '_ {
    std::iter::once(&a.outer)
        .chain(a.holes.iter())
        .flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])))
}

impl Area {
    pub fn contains(&self, p: P) -> bool {
        in_ring(p, &self.outer) && !self.holes.iter().any(|h| in_ring(p, h))
    }
    /// Distance from a point to the nearest wall face of the area.
    pub fn clearance(&self, p: P) -> f64 {
        edges(self)
            .map(|(a, b)| seg_dist(p, a, b))
            .fold(f64::INFINITY, f64::min)
    }
    fn bbox(&self) -> (P, P) {
        let xs = self.outer.iter().map(|p| p.0);
        let ys = self.outer.iter().map(|p| p.1);
        let lo = (
            xs.clone().fold(f64::INFINITY, f64::min),
            ys.clone().fold(f64::INFINITY, f64::min),
        );
        let hi = (
            xs.fold(f64::NEG_INFINITY, f64::max),
            ys.fold(f64::NEG_INFINITY, f64::max),
        );
        (lo, hi)
    }
    /// The area's outer ring turned counter-clockwise, so its inside is left of every edge.
    pub(super) fn ccw(&self) -> Vec<P> {
        let r = &self.outer;
        let s: f64 = (0..r.len())
            .map(|i| r[i].0 * r[(i + 1) % r.len()].1 - r[(i + 1) % r.len()].0 * r[i].1)
            .sum();
        let mut v = r.clone();
        if s < 0.0 {
            v.reverse();
        }
        v
    }
}

/// Positions along one axis of length `l`: at most `step` apart, at least `clear` from both ends.
fn axis(l: f64, step: f64, clear: f64) -> Vec<f64> {
    let n = (l / step).ceil().max(1.0) as usize;
    let half = l / (2.0 * n as f64);
    if half + 1e-9 >= clear {
        return (0..n).map(|i| (i as f64 + 0.5) * l / n as f64).collect();
    }
    let inner = l - 2.0 * clear;
    if inner <= 1e-9 {
        return vec![l / 2.0];
    }
    let m = (inner / step).ceil() as usize + 1;
    (0..m)
        .map(|i| clear + i as f64 * inner / (m - 1) as f64)
        .collect()
}

/// An even grid in `a`: one point per cell of at most `step` × `step`, every point at least
/// `clear` from the walls. A room too small for the clearance gets one point at its middle.
pub fn grid(a: &Area, step: f64, clear: f64) -> Vec<P> {
    let (lo, hi) = a.bbox();
    let xs = axis(hi.0 - lo.0, step, clear);
    let ys = axis(hi.1 - lo.1, step, clear);
    let mut out = vec![];
    for y in &ys {
        for x in &xs {
            let p = (lo.0 + x, lo.1 + y);
            if a.contains(p) && a.clearance(p) + 1e-9 >= clear {
                out.push(p);
            }
        }
    }
    if out.is_empty() {
        let c = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
        if a.contains(c) {
            out.push(c);
        }
    }
    out
}

/// A footprint: centre, half sizes along its own axes, rotation (radians).
#[derive(Clone, Copy, Debug)]
struct Rect {
    c: P,
    hw: f64,
    hd: f64,
    ang: f64,
}

impl Rect {
    fn corners(&self) -> [P; 4] {
        [
            (-self.hw, -self.hd),
            (self.hw, -self.hd),
            (self.hw, self.hd),
            (-self.hw, self.hd),
        ]
        .map(|q| {
            let r = rot(q, self.ang);
            (self.c.0 + r.0, self.c.1 + r.1)
        })
    }
    fn aabb(&self) -> (P, P) {
        let cs = self.corners();
        let lo = (
            cs.iter().map(|p| p.0).fold(f64::INFINITY, f64::min),
            cs.iter().map(|p| p.1).fold(f64::INFINITY, f64::min),
        );
        let hi = (
            cs.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max),
            cs.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max),
        );
        (lo, hi)
    }
    fn overlaps(&self, o: &Rect) -> bool {
        let (a0, a1) = self.aabb();
        let (b0, b1) = o.aabb();
        a0.0 < b1.0 - 0.02 && b0.0 < a1.0 - 0.02 && a0.1 < b1.1 - 0.02 && b0.1 < a1.1 - 0.02
    }
    fn dist(&self, p: P) -> f64 {
        let q = rot(sub(p, self.c), -self.ang);
        let dx = (q.0.abs() - self.hw).max(0.0);
        let dy = (q.1.abs() - self.hd).max(0.0);
        dx.hypot(dy)
    }
}

/// The room as furniture sees it: its outline, the door swings to keep free, what is placed.
pub struct Plan<'a> {
    pub area: &'a Area,
    pub doors: Vec<P>,
    taken: Vec<Rect>,
    pub puts: Vec<Put>,
    /// The site's true north, degrees counter-clockwise from plan +y: what `wall` means by north.
    pub north_deg: f64,
}

/// Free space kept in front of a door, m.
const DOOR_FREE: f64 = 0.9;
/// Gap between units side by side, so their bodies never touch, m.
const ROW_GAP: f64 = 0.01;

impl<'a> Plan<'a> {
    pub fn new(area: &'a Area, doors: Vec<P>) -> Self {
        Plan {
            area,
            doors,
            taken: vec![],
            puts: vec![],
            north_deg: 0.0,
        }
    }

    fn fits(&self, r: &Rect) -> bool {
        r.corners()
            .iter()
            .all(|c| self.area.contains(*c) && self.area.clearance(*c) > 0.005)
            && !self.taken.iter().any(|t| t.overlaps(r))
            && self.doors.iter().all(|d| r.dist(*d) >= DOOR_FREE)
    }

    /// Places `s` with its front facing `ang + 180°` turned (front is local −y) when it fits.
    fn try_put(&mut self, s: &Size, c: P, ang: f64) -> bool {
        let r = Rect {
            c,
            hw: s.w / 2.0,
            hd: s.d / 2.0,
            ang,
        };
        if !self.fits(&r) {
            return false;
        }
        self.taken.push(r);
        self.puts.push(Put {
            family: s.family.clone(),
            ty: s.ty.clone(),
            at: c,
            rot_deg: ang.to_degrees(),
            facing: None,
            free_z: None,
            flow: None,
            drop: None,
        });
        true
    }

    /// Edges of the outline, longest first, as (start, end, inward normal, length).
    fn walls(&self) -> Vec<(P, P, P, f64)> {
        let r = self.area.ccw();
        let mut v: Vec<(P, P, P, f64)> = (0..r.len())
            .map(|i| {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                let l = len(sub(b, a));
                let n = if l > 1e-9 {
                    (-(b.1 - a.1) / l, (b.0 - a.0) / l)
                } else {
                    (0.0, 0.0)
                };
                (a, b, n, l)
            })
            .filter(|e| e.3 > 0.5)
            .collect();
        v.sort_by(|x, y| y.3.total_cmp(&x.3));
        v
    }

    /// The wall the words name: north, south, east, west (its face looks the other way), or the
    /// longest one.
    pub fn wall(&self, side: Option<&str>) -> Result<(P, P, P, f64), String> {
        let all = self.walls();
        let Some(side) = side else {
            return all
                .first()
                .copied()
                .ok_or_else(|| "the room has no wall to stand along".to_string());
        };
        let Some(side_v) = side_dir(side) else {
            return Err(format!(
                "wall {side}: use north, south, east, west or wall:ID"
            ));
        };
        let out = plan_dir(self.north_deg, side_v);
        // the wall lies on that side: its inward normal points away from it
        let score = |e: &(P, P, P, f64)| -(e.2 .0 * out.0 + e.2 .1 * out.1);
        all.iter()
            .filter(|e| score(e) > 0.7)
            .max_by(|x, y| (score(x) * 10.0 + x.3).total_cmp(&(score(y) * 10.0 + y.3)))
            .copied()
            .ok_or_else(|| format!("the room has no wall on its {side} side"))
    }

    /// The face of the room along the axis of a wall from `a` to `b`.
    pub fn wall_near(&self, a: P, b: P) -> Option<(P, P, P, f64)> {
        let mid = |p: P, q: P| ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
        self.walls()
            .into_iter()
            .map(|e| (seg_dist(mid(e.0, e.1), a, b), e))
            .filter(|x| x.0 < 0.6)
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|x| x.1)
    }

    /// Families side by side along one wall, backs to it, from the first free stretch long
    /// enough; what does not fit is named.
    pub fn row(&mut self, wall: (P, P, P, f64), items: &[Size], gap: f64) -> Vec<String> {
        let (a, b, n, l) = wall;
        let t = ((b.0 - a.0) / l, (b.1 - a.1) / l);
        let ang = n.0.atan2(-n.1);
        let total: f64 =
            items.iter().map(|s| s.w).sum::<f64>() + gap * items.len().saturating_sub(1) as f64;
        let mut missed = vec![];
        let at = |s: f64, it: &Size| {
            (
                a.0 + t.0 * s + n.0 * (it.d / 2.0 + 0.01),
                a.1 + t.1 * s + n.1 * (it.d / 2.0 + 0.01),
            )
        };
        // try the whole row from each start, stepping along the wall, then one by one
        let mut start = 0.02;
        while start + total <= l - 0.02 + 1e-9 {
            let mut s = start;
            let mut trial = Plan {
                area: self.area,
                doors: self.doors.clone(),
                taken: self.taken.clone(),
                puts: vec![],
                north_deg: self.north_deg,
            };
            let ok = items.iter().all(|it| {
                let c = at(s + it.w / 2.0, it);
                s += it.w + gap;
                trial.try_put(it, c, ang)
            });
            if ok {
                self.taken = trial.taken;
                self.puts.extend(trial.puts);
                return missed;
            }
            start += 0.1;
        }
        let mut s = 0.02;
        for it in items {
            let mut done = false;
            let before = s;
            while s + it.w <= l - 0.02 + 1e-9 {
                if self.try_put(it, at(s + it.w / 2.0, it), ang) {
                    done = true;
                    s += it.w + gap;
                    break;
                }
                s += 0.1;
            }
            if !done {
                // the scan ran to the wall's end: the next item starts again where this one did
                s = before;
                missed.push(it.family.clone());
            }
        }
        missed
    }

    /// Desks with chairs on a grid along the longest wall, about one per `per` m².
    pub fn desks(&mut self, desk: &Size, chair: &Size, per: f64) -> usize {
        let Some((a, b, _, _)) = self.walls().first().copied() else {
            return 0;
        };
        let u = sub(b, a);
        let phi = u.1.atan2(u.0);
        let local: Vec<P> = self.area.outer.iter().map(|p| rot(*p, -phi)).collect();
        let lo = (
            local.iter().map(|p| p.0).fold(f64::INFINITY, f64::min),
            local.iter().map(|p| p.1).fold(f64::INFINITY, f64::min),
        );
        let hi = (
            local.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max),
            local.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max),
        );
        let want = ((self.area.area / per).floor() as usize).max(1);
        let (mw, md) = (desk.w + 0.6, desk.d + 0.8 + 0.9);
        let mut placed = 0;
        let mut y = lo.1 + 0.3;
        while y + desk.d + 0.8 <= hi.1 - 0.3 + 1e-9 && placed < want {
            let mut x = lo.0 + 0.3;
            while x + desk.w <= hi.0 - 0.3 + 1e-9 && placed < want {
                let dc = rot((x + desk.w / 2.0, y + 0.8 + desk.d / 2.0), phi);
                let cc = rot((x + desk.w / 2.0, y + 0.8 - chair.d / 2.0 - 0.05), phi);
                let before = (self.taken.len(), self.puts.len());
                if self.try_put(desk, dc, phi) && self.try_put(chair, cc, phi + PI) {
                    placed += 1;
                } else {
                    self.taken.truncate(before.0);
                    self.puts.truncate(before.1);
                }
                x += mw;
            }
            y += md;
        }
        placed
    }

    /// A meeting table of `tables` units in a row along the longest wall's direction, centred,
    /// with `seats` chairs on its two long sides.
    pub fn meeting(&mut self, table: &Size, chair: &Size, seats: usize) -> Result<(), String> {
        let Some((a, b, _, _)) = self.walls().first().copied() else {
            return Err("the room has no wall".into());
        };
        let u = sub(b, a);
        let phi = u.1.atan2(u.0);
        let near = (seats.div_ceil(2), seats / 2);
        let need = near.0 as f64 * 0.7;
        let units = (need / table.w).ceil().max(1.0) as usize;
        let length = units as f64 * table.w + (units - 1) as f64 * ROW_GAP;
        let (lo, hi) = self.area.bbox();
        let mut c = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
        if !self.area.contains(c) {
            let n = self.area.outer.len() as f64;
            c = (
                self.area.outer.iter().map(|p| p.0).sum::<f64>() / n,
                self.area.outer.iter().map(|p| p.1).sum::<f64>() / n,
            );
        }
        // the whole set with a passage round it must fit before anything is placed
        let span = Rect {
            c,
            hw: length / 2.0 + 0.6,
            hd: table.d / 2.0 + chair.d + 0.15 + 0.6,
            ang: phi,
        };
        if !span.corners().iter().all(|p| self.area.contains(*p)) {
            return Err(format!(
                "a table for {seats} needs about {:.1} x {:.1} m with chairs and a passage; {} is {:.1} m²: give fewer seats or a larger room",
                2.0 * span.hw,
                2.0 * span.hd,
                self.area.label,
                self.area.area
            ));
        }
        let along = |s: f64, off: f64| {
            let q = rot((s, off), phi);
            (c.0 + q.0, c.1 + q.1)
        };
        for i in 0..units {
            let s = -length / 2.0 + i as f64 * (table.w + ROW_GAP) + table.w / 2.0;
            if !self.try_put(table, along(s, 0.0), phi) {
                return Err(format!(
                    "the table does not fit in {} clear of its doors",
                    self.area.label
                ));
            }
        }
        let off = table.d / 2.0 + chair.d / 2.0 + 0.05;
        for (count, side) in [(near.0, -1.0), (near.1, 1.0)] {
            for i in 0..count {
                let s = -length / 2.0 + (i as f64 + 0.5) * length / count as f64;
                // a chair's front is its local -y: the near side turns to face the table
                let ang = if side < 0.0 { phi + PI } else { phi };
                if !self.try_put(chair, along(s, side * off), ang) {
                    return Err(format!(
                        "chair {} does not fit in {}",
                        i + 1,
                        self.area.label
                    ));
                }
            }
        }
        Ok(())
    }
}

/// A family type's plan size, m: width along its front, depth from front to back.
#[derive(Clone, Debug)]
pub struct Size {
    pub family: String,
    pub ty: String,
    pub w: f64,
    pub d: f64,
    pub hosting: Hosting,
}

/// The size of `family` (its first type unless `ty` names one) from the known families.
pub fn size_of(known: &[Known], family: &str, ty: Option<&str>) -> Result<Size, String> {
    let low = family.trim().to_lowercase();
    let k = known
        .iter()
        .find(|k| k.fam.name.trim().to_lowercase() == low)
        .or_else(|| match super::fam_find::named(known, family) {
            super::fam_find::Named::Is(k) => Some(k),
            _ => None,
        })
        .ok_or_else(|| super::mep_tools::no_family(known, family))?;
    let types: Vec<String> = if k.types.is_empty() {
        k.fam.types.iter().map(|t| t.name.clone()).collect()
    } else {
        k.types.iter().map(|t| t.1.clone()).collect()
    };
    let ty = match ty {
        Some(t) if types.iter().any(|x| x == t) => t.to_string(),
        Some(t) => {
            return Err(format!(
                "{} has no type {t}; its types: {}",
                k.fam.name,
                types.join(", ")
            ))
        }
        None => types
            .first()
            .cloned()
            .ok_or_else(|| format!("{} has no type", k.fam.name))?,
    };
    let vals = k.fam.type_values(&ty).unwrap_or(&[]);
    let r = k.fam.resolve(vals, &[]).ok();
    let num = |n: &str| {
        r.as_ref()
            .and_then(|r| r.num(n))
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    let small = if matches!(k.fam.hosting, Hosting::Ceiling) {
        0.3
    } else {
        0.6
    };
    let w = num("Width")
        .or(num("Length"))
        .or(num("Size"))
        .or(num("Diameter"))
        .or(num("Deflector"))
        .unwrap_or(small);
    let d = if num("Width").is_some() {
        num("Depth").or(num("Length"))
    } else {
        num("Depth")
    }
    .or(num("Size"))
    .or(num("Diameter"))
    .or(num("Deflector"))
    .unwrap_or(small);
    Ok(Size {
        family: k.fam.name.clone(),
        ty,
        w,
        d,
        hosting: k.fam.hosting,
    })
}

// ---------- the model side ----------

/// Room labels as the person reads them: number and name.
fn label(number: &str, name: &str) -> String {
    match (number.trim(), name.trim()) {
        ("", n) => n.to_string(),
        (k, "") => k.to_string(),
        (k, n) => format!("{k} {n}"),
    }
}

/// Does `want` name this room: its id (room:ID), number or name, or a word of its name in
/// the singular or plural (office finds Office 2.14 and Offices).
fn names_room(want: &str, id: i64, number: &str, name: &str) -> bool {
    let w = want.trim().to_lowercase();
    if w.is_empty() {
        return false;
    }
    if let Some(n) = w
        .strip_prefix("room:")
        .and_then(|s| s.trim().parse::<i64>().ok())
    {
        return n == id;
    }
    let (num, nm) = (number.trim().to_lowercase(), name.trim().to_lowercase());
    if w == num || w == nm || w == label(&num, &nm) {
        return true;
    }
    let plural = |a: &str, b: &str| {
        a == b
            || ["s", "es"]
                .iter()
                .any(|s| format!("{a}{s}") == b || format!("{b}{s}") == a)
    };
    w.chars().count() >= 3
        && (nm.contains(&w)
            || nm
                .split(|c: char| !c.is_alphanumeric())
                .any(|part| !part.is_empty() && plural(part, &w)))
}

/// The words of `rooms`: one text or a list of texts.
pub fn room_words(v: &J) -> Result<Vec<String>, String> {
    match v {
        J::Null => Ok(vec![]),
        J::String(s) => Ok(vec![s.clone()]),
        J::Array(a) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| "rooms: names or numbers as text".to_string())
            })
            .collect(),
        _ => Err("rooms: a room name or number, or a list of them".into()),
    }
}

/// The rooms of `level` that `want` names (every one when empty); a level with no rooms gives
/// the areas its walls close. A word no room answers to is refused with the rooms there are.
pub fn areas(m: &Model, level: i64, want: &[String]) -> Result<Vec<Area>, String> {
    let rows: Vec<(i64, String, String, f64)> = {
        let mut st = m
            .sql()
            .prepare("SELECT id, name, number, height FROM room WHERE level=?1 ORDER BY id")
            .map_err(|e| e.to_string())?;
        let rows = st
            .query_map([level], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?
    };
    let mut all = vec![];
    let mut open = vec![];
    for (id, name, number, h) in &rows {
        if !want.is_empty() && !want.iter().any(|w| names_room(w, *id, number, name)) {
            continue;
        }
        let q = m.room_quantities(*id).map_err(|e| e.to_string())?;
        match q.as_ref().and_then(|q| {
            q.rings
                .split_first()
                .map(|(o, hs)| (o.clone(), hs.to_vec(), q.area))
        }) {
            Some((outer, holes, area)) => all.push(Area {
                room: Some(*id),
                label: label(number, name),
                name: name.clone(),
                outer,
                holes,
                area,
                height: (*h > 0.0).then_some(*h),
            }),
            None => open.push(label(number, name)),
        }
    }
    if !all.is_empty() {
        return Ok(all);
    }
    if !open.is_empty() {
        return Err(format!(
            "walls do not close {}: close them or add room separators (add_room_separator)",
            open.join(", ")
        ));
    }
    if !want.is_empty() {
        let names: Vec<String> = rows.iter().take(20).map(|r| label(&r.2, &r.1)).collect();
        let there = if names.is_empty() {
            "it has no rooms (place_rooms makes them)".to_string()
        } else {
            format!("its rooms: {}", names.join(", "))
        };
        return Err(format!(
            "no room of level {level} answers to {}; {there}",
            want.join(", ")
        ));
    }
    let regions = m.room_regions(level).map_err(|e| e.to_string())?;
    if regions.is_empty() {
        return Err(format!(
            "level {level} has no rooms and its walls close no area: place rooms (place_rooms) or walls first, or give items with at"
        ));
    }
    Ok(regions
        .iter()
        .enumerate()
        .map(|(i, r)| Area {
            room: None,
            name: String::new(),
            label: if regions.len() == 1 {
                "the area the walls close".to_string()
            } else {
                format!("area {} closed by walls", i + 1)
            },
            outer: r.outer.iter().map(|p| (p.x, p.y)).collect(),
            holes: r
                .holes
                .iter()
                .map(|h| h.iter().map(|p| (p.x, p.y)).collect())
                .collect(),
            area: r.area,
            height: None,
        })
        .collect())
}

/// Door middles of a level, where furniture keeps the swing free.
pub fn doors(m: &Model, level: i64) -> Vec<P> {
    let q = "SELECT w.ax, w.ay, w.bx, w.by, o.along, o.width, COALESCE(w.bulge, 0) FROM opening o JOIN wall w ON w.id=o.wall \
             WHERE o.kind='door' AND w.level=?1";
    let Ok(mut st) = m.sql().prepare(q) else {
        return vec![];
    };
    let rows = st.query_map([level], |r| {
        let (a, b) = (
            ddc_geom::v2(r.get(0)?, r.get(1)?),
            ddc_geom::v2(r.get(2)?, r.get(3)?),
        );
        let (along, width): (f64, f64) = (r.get(4)?, r.get(5)?);
        Ok((
            ddc_geom::arc::opening_axis(a, b, r.get(6)?, along, width),
            along + width / 2.0,
        ))
    });
    let Ok(rows) = rows else { return vec![] };
    rows.filter_map(Result::ok)
        .filter_map(|((a, b), s)| {
            let l = (b - a).len();
            (l > 1e-9).then(|| (a.x + (b.x - a.x) * s / l, a.y + (b.y - a.y) * s / l))
        })
        .collect()
}

/// Ceiling height at a point of a level when no ceiling holds it: the room's height, else just
/// under the level's lowest wall top, else under the storey above.
pub fn ceiling_z(m: &Model, level: i64, at: P) -> f64 {
    let storey = m.storey_band(level).map(|(lo, hi)| hi - lo).unwrap_or(3.0);
    let room = areas(m, level, &[]).ok().and_then(|v| {
        v.into_iter()
            .find(|a| a.contains(at))
            .and_then(|a| a.height)
    });
    let wall: Option<f64> = m
        .sql()
        .query_row(
            "SELECT min(height) FROM wall WHERE level=?1",
            [level],
            |r| r.get::<_, Option<f64>>(0),
        )
        .ok()
        .flatten()
        .filter(|h| *h > 0.5);
    let z = room.or(wall.map(|h| h - 0.3)).unwrap_or(storey - 0.3);
    z.min(storey - 0.2).max(0.5)
}

const FILL_FORM: &str = "fill is {\"family\": \"Sprinkler Head\", \"type\"?: text, \"rooms\"?: [names or numbers], \"max_area_m2\"?: area one item serves, \"spacing_m\"?: grid step, \"wall_clear_m\"?: least distance from walls (default 0.5)}";
const FURNISH_FORM: &str = "furnish is {\"rooms\"?: [names or numbers], \"set\"?: a room use (office, bath, classroom, ward, ...) when the room has none, \"seats\"?: meeting table size, \"wall\"?: north|south|east|west|wall:ID, \"families\"?: [library names in a row along that wall]}";

fn pos(v: &J, k: &str) -> Result<Option<f64>, String> {
    match &v[k] {
        J::Null => Ok(None),
        x => x
            .as_f64()
            .filter(|f| f.is_finite() && *f > 0.0)
            .map(Some)
            .ok_or_else(|| format!("{k} must be a positive number of metres")),
    }
}

/// The most items one fill call lays out: more would hold up Apply for minutes.
const FILL_MAX: usize = ddc_ai::limits::FURNISH_FILL.us();

fn over_cap(n: usize, step: f64) -> Option<String> {
    (n > FILL_MAX).then(|| format!("fill would place over {FILL_MAX} items in one call at a {step:.2} m grid; increase spacing_m or max_area_m2, or name fewer rooms"))
}

/// `fill`: the items of an even grid of one family in the rooms, and a note per room.
pub fn fill(
    m: &Model,
    known: &[Known],
    level: i64,
    f: &J,
) -> Result<(Vec<J>, Vec<RoomNote>), String> {
    if !f.is_object() {
        return Err(FILL_FORM.into());
    }
    let family = f["family"]
        .as_str()
        .ok_or_else(|| format!("fill needs family; {FILL_FORM}"))?;
    let size = size_of(known, family, f["type"].as_str())?;
    if matches!(size.hosting, Hosting::Wall) {
        return Err(format!("{} hangs on a wall: fill lays ceiling or floor families out; give items with at next to a wall", size.family));
    }
    let step = match (pos(f, "spacing_m")?, pos(f, "max_area_m2")?) {
        (Some(s), _) => s,
        (None, Some(a)) => a.sqrt(),
        (None, None) => default_area_per_item(&size.family).sqrt(),
    };
    if step < 0.3 {
        return Err("spacing_m (or the root of max_area_m2) must be at least 0.3 m".into());
    }
    let clear = match &f["wall_clear_m"] {
        J::Null => 0.5,
        x => x
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .ok_or("wall_clear_m must be 0 or more metres")?,
    };
    let rooms = areas(m, level, &room_words(&f["rooms"])?)?;
    let busy = occupied(m, level, matches!(size.hosting, Hosting::Ceiling));
    let half = size.w.max(size.d) / 2.0;
    let air = air_terminal(known, &size);
    let lead = air.is_none().then(|| lead_up(known, &size)).flatten();
    let homes = air.is_some() && Floor::of(m, level).lived_in;
    let under = soffit(m, level);
    let clear_z = under_beams(m, level, under);
    // the main takes its height over every terminal's bend
    let all_air: f64 = match &air {
        Some(t) => rooms.iter().filter_map(|a| t.need(m, a, homes)).sum(),
        None => 0.0,
    };
    let mut items = vec![];
    let mut notes = vec![];
    for a in &rooms {
        // the air a room of this use needs, shared by its terminals
        let need = air.as_ref().and_then(|t| t.need(m, a, homes));
        if need == Some(0.0) && f["rooms"].is_null() {
            notes.push(RoomNote {
                room: a.label.clone(),
                placed: 0,
                note: Some("needs none of this air by its use".into()),
            });
            continue;
        }
        let pts = grid(a, step, clear);
        if let Some(e) = over_cap(items.len() + pts.len(), step) {
            return Err(e);
        }
        let pts: Vec<P> = pts
            .into_iter()
            .map(|p| clear_of(a, &busy, p, half, step, clear))
            .collect();
        let overlapping = pts.iter().filter(|p| !is_free(&busy, **p, half)).count();
        let mut note = RoomNote {
            room: a.label.clone(),
            placed: pts.len(),
            note: None,
        };
        if overlapping > 0 {
            note.note = Some(format!("{overlapping} of them overlap items already there: no free spot within a third of the spacing; give a larger spacing_m or move the others"));
        } else if pts.is_empty() {
            note.note = Some(format!("no point of it is {clear} m from its walls"));
        } else if pts.iter().any(|p| a.clearance(*p) + 1e-9 < clear) {
            note.note = Some(format!(
                "too small for {clear} m from the walls: one item in the middle"
            ));
        }
        notes.push(note);
        // one height for the room: every item would look it up again
        let mut z = pts
            .first()
            .filter(|_| matches!(size.hosting, Hosting::Ceiling))
            .map(|p| ceiling_z(m, level, *p));
        let mut ty = size.ty.clone();
        let mut flow = None;
        let mut drop = None;
        if let Some(l) = &lead {
            if l.hangs {
                // held by the floor above, low enough for its pipe or cable to turn into it
                z = z.map(|_| under - FACE);
                drop = z.map(|z| (z - clear_z + l.above).min((z - LOW_CEILING).max(0.0)));
            } else {
                z = z.map(|z| z.min((clear_z - l.above).max(LOW_CEILING.min(z))));
            }
        }
        if let Some(t) = &air {
            if let Some(q) = need.filter(|q| *q > 0.0 && !pts.is_empty()) {
                let each = (q / pts.len() as f64 / 5.0).ceil() * 5.0;
                flow = Some(each);
                if f["type"].is_null() {
                    ty = t.for_flow(each).unwrap_or(ty);
                }
            }
            // the duct turns into the neck above the terminal, so it hangs that far under the floor above
            let main = (all_air / 3600.0 / MAIN_SPEED * 4.0 / std::f64::consts::PI)
                .sqrt()
                .min(FLAT_MAIN);
            z = z.map(|z| z.min((clear_z - t.above - main / 2.0).max(LOW_CEILING.min(z))));
        }
        items.extend(pts.iter().map(|p| {
            Put {
                family: size.family.clone(),
                ty: ty.clone(),
                at: *p,
                rot_deg: 0.0,
                facing: None,
                free_z: z,
                flow,
                drop,
            }
            .item()
        }));
    }
    Ok((items, notes))
}

/// Lowest an air terminal is hung to leave room for its duct, m.
const LOW_CEILING: f64 = 2.4;
/// Air speed in a main, m/s, and the height past which the planner lays it flat, m.
const MAIN_SPEED: f64 = 5.0;
const FLAT_MAIN: f64 = 0.3;
/// How far under the structure a piece is fixed, m.
const FACE: f64 = 0.02;
/// Depth of the floor above, with its finish, m.
const FLOOR_DEPTH: f64 = 0.3;

/// An air terminal family: what its duct needs above the face, and the air each type carries.
struct AirTerminal {
    extract: bool,
    /// Neck, bend and the gap to the structure above the terminal's origin, m.
    above: f64,
    /// Types with their air, the smallest first, m3/h.
    types: Vec<(f64, String)>,
}

impl AirTerminal {
    /// Air of its kind a room needs by its use, m3/h.
    fn need(&self, m: &Model, a: &Area, homes: bool) -> Option<f64> {
        let (supply, extract) = room_air(use_of(m, a)?, a.area, a.height.unwrap_or(3.0), homes);
        Some(if self.extract { extract } else { supply })
    }

    /// The smallest type that carries `q`, else the largest.
    fn for_flow(&self, q: f64) -> Option<String> {
        self.types
            .iter()
            .find(|t| t.0 + 1e-6 >= q)
            .or(self.types.last())
            .map(|t| t.1.clone())
    }
}

/// The family read as an air terminal: a ceiling piece whose duct goes up from it.
fn air_terminal(known: &[Known], size: &Size) -> Option<AirTerminal> {
    use ddc_geom::{component::PortSide, mep::Domain};
    let k = known
        .iter()
        .find(|k| k.fam.name == size.family)
        .filter(|k| matches!(k.fam.hosting, Hosting::Ceiling))?;
    let at = k
        .fam
        .resolve(k.fam.type_values(&size.ty).unwrap_or(&[]), &[])
        .ok()?;
    let port = k
        .fam
        .ports(&at)
        .ok()?
        .into_iter()
        .find(|p| p.domain == Domain::Duct && p.dir.z > 0.5)?;
    let mut types: Vec<(f64, String)> = k
        .fam
        .types
        .iter()
        .filter_map(|t| {
            Some((
                k.fam
                    .resolve(k.fam.type_values(&t.name).unwrap_or(&[]), &[])
                    .ok()?
                    .num("Flow")?,
                t.name.clone(),
            ))
        })
        .collect();
    types.sort_by(|a, b| a.0.total_cmp(&b.0));
    // room air leaves through an outlet, whatever the network is called
    let extract = k
        .fam
        .connectors
        .iter()
        .any(|c| c.name == port.name && c.side == Some(PortSide::Outlet));
    Some(AirTerminal {
        extract,
        above: port.at.z + 1.5 * port.size + 0.1,
        types,
    })
}

/// Room a pipe or a cable needs over a ceiling piece to turn into it, m.
const LEAD_ROOM: f64 = 0.25;

/// A ceiling piece fed by a pipe or a cable from above.
struct LeadUp {
    /// Connector height and the room over it, m.
    above: f64,
    /// It has an instance `Drop`: it stays held by the floor above and hangs lower.
    hangs: bool,
}

fn lead_up(known: &[Known], size: &Size) -> Option<LeadUp> {
    let k = known
        .iter()
        .find(|k| k.fam.name == size.family)
        .filter(|k| matches!(k.fam.hosting, Hosting::Ceiling))?;
    let at = k
        .fam
        .resolve(k.fam.type_values(&size.ty).unwrap_or(&[]), &[])
        .ok()?;
    let port = k.fam.ports(&at).ok()?.into_iter().find(|p| p.dir.z > 0.5)?;
    let drop = k.fam.params.iter().any(|p| p.name == "Drop" && p.instance);
    let own = if drop {
        at.num("Drop").unwrap_or(0.0)
    } else {
        0.0
    };
    // a pendant already hangs low enough
    let above = (port.at.z + own + LEAD_ROOM).max(own);
    (own < LEAD_ROOM).then_some(LeadUp { above, hangs: drop })
}

/// Underside of what closes a storey from above, m over its floor: the floor of the next level,
/// else the top of the storey's lowest walls.
fn soffit(m: &Model, level: i64) -> f64 {
    let all = m.level_list().unwrap_or_default();
    let z = all.iter().find(|l| l.0 == level).map_or(0.0, |l| l.2);
    let next = all
        .iter()
        .map(|l| l.2)
        .filter(|e| *e > z + 1e-6)
        .fold(f64::INFINITY, f64::min);
    if next.is_finite() {
        return next - z - FLOOR_DEPTH;
    }
    let q = "SELECT min(height) FROM wall WHERE level=?1 AND height > 2.0";
    let h = m
        .sql()
        .query_row(q, [level], |r| r.get::<_, Option<f64>>(0))
        .ok()
        .flatten();
    h.unwrap_or(3.0)
}

/// The same clear of the beams of the storey, m over its floor.
fn under_beams(m: &Model, level: i64, soffit: f64) -> f64 {
    let z = m
        .level_list()
        .ok()
        .and_then(|l| l.into_iter().find(|x| x.0 == level))
        .map_or(0.0, |l| l.2);
    let beams = m.member_meshes().unwrap_or_default();
    let low = beams
        .iter()
        .filter(|b| b.0 == "beam")
        .map(|b| b.3.positions.iter().fold(f64::INFINITY, |l, p| l.min(p.z)) - z);
    low.filter(|h| *h > 2.0 && *h < soffit)
        .fold(soffit, f64::min)
}

/// Plan boxes of the components already on a level's ceiling (or floor), world metres.
pub(super) fn occupied(m: &Model, level: i64, ceiling: bool) -> Vec<(P, P)> {
    let elev = m
        .level_list()
        .ok()
        .and_then(|l| l.into_iter().find(|x| x.0 == level).map(|x| x.2))
        .unwrap_or(0.0);
    let q = "SELECT q.x0, q.y0, q.x1, q.y1, q.z0, q.z1 FROM comp c JOIN comp_qty q ON q.comp=c.id WHERE c.level=?1";
    let Ok(mut st) = m.sql().prepare(q) else {
        return vec![];
    };
    let rows = st.query_map([level], |r| {
        Ok((
            (r.get::<_, f64>(0)?, r.get::<_, f64>(1)?),
            (r.get::<_, f64>(2)?, r.get::<_, f64>(3)?),
            r.get::<_, f64>(4)?,
            r.get::<_, f64>(5)?,
        ))
    });
    let Ok(rows) = rows else { return vec![] };
    rows.filter_map(Result::ok)
        .filter(|(_, _, z0, z1)| {
            if ceiling {
                *z1 > elev + 1.8
            } else {
                *z0 < elev + 1.2
            }
        })
        .map(|(lo, hi, _, _)| (lo, hi))
        .collect()
}

/// An item of half-size `half` at `q` touches none of the boxes `busy`.
fn is_free(busy: &[(P, P)], q: P, half: f64) -> bool {
    busy.iter().all(|(lo, hi)| {
        q.0 + half + 0.05 <= lo.0
            || q.0 - half - 0.05 >= hi.0
            || q.1 + half + 0.05 <= lo.1
            || q.1 - half - 0.05 >= hi.1
    })
}

/// A grid point moved off what is already there (lights beside sprinklers), by at most a third
/// of the grid step, still clear of the walls; the point itself when nothing near is free.
pub(super) fn clear_of(a: &Area, busy: &[(P, P)], p: P, half: f64, step: f64, clear: f64) -> P {
    let free = |q: P| is_free(busy, q, half);
    if free(p) {
        return p;
    }
    let reach = step / 3.0;
    let mut d = 0.1;
    while d <= reach + 1e-9 {
        for q in [
            (p.0 + d, p.1),
            (p.0 - d, p.1),
            (p.0, p.1 + d),
            (p.0, p.1 - d),
        ] {
            if free(q) && a.contains(q) && a.clearance(q) + 1e-9 >= clear.min(a.clearance(p)) {
                return q;
            }
        }
        d += 0.1;
    }
    p
}

/// The library families of a set; `seats` sizes a meeting table.
fn set_sizes(known: &[Known], names: &[&str]) -> Result<Vec<Size>, String> {
    names.iter().map(|n| size_of(known, n, None)).collect()
}

/// The use of a room: its stored kind, else what its name says.
fn use_of(m: &Model, a: &Area) -> Option<RoomKind> {
    let stored = a
        .room
        .and_then(|id| super::gen_import::prop(m, "room", id, super::gen_import::ROOM_KIND));
    stored
        .and_then(|s| super::gen_import::kind_word(&s))
        .or_else(|| kinds::of_name(&a.name))
}

/// The level as the fit-out rules see it: openings, and what stands on the floor.
struct Floor {
    openings: Vec<RoomOpening>,
    taken: Vec<[P; 4]>,
    /// A building people live in: its baths and kitchens are a household's.
    lived_in: bool,
    /// More than one kitchen and no unit names: each room counts as its own household.
    many: bool,
}

/// Free floor kept about a stair, m; half the footprint kept about a column, m.
const STAIR_FREE: f64 = 0.6;
const COLUMN_HALF: f64 = 0.25;

impl Floor {
    fn of(m: &Model, level: i64) -> Floor {
        let q = "SELECT w.ax, w.ay, w.bx, w.by, o.along, o.width, o.kind FROM opening o JOIN wall w ON w.id=o.wall WHERE w.level=?1";
        let mut openings = vec![];
        if let Ok(mut st) = m.sql().prepare(q) {
            let rows = st.query_map([level], |r| {
                let f = |k: usize| r.get::<_, f64>(k);
                Ok((
                    (f(0)?, f(1)?),
                    (f(2)?, f(3)?),
                    f(4)?,
                    f(5)?,
                    r.get::<_, String>(6)?,
                ))
            });
            for (a, b, along, width, kind) in rows.into_iter().flatten().flatten() {
                let l = len(sub(b, a));
                if l > 1e-9 {
                    let at = |t: f64| (a.0 + (b.0 - a.0) * t / l, a.1 + (b.1 - a.1) * t / l);
                    openings.push(RoomOpening {
                        a: at(along),
                        b: at(along + width),
                        door: kind.to_lowercase().contains("door"),
                    });
                }
            }
        }
        let square = |lo: P, hi: P| [lo, (hi.0, lo.1), hi, (lo.0, hi.1)];
        let mut taken: Vec<[P; 4]> = occupied(m, level, false)
            .into_iter()
            .map(|(lo, hi)| square(lo, hi))
            .collect();
        let points = |q: &str| -> Vec<P> {
            let Ok(mut st) = m.sql().prepare(q) else {
                return vec![];
            };
            let Ok(rows) = st.query_map([level], |r| Ok((r.get(0)?, r.get(1)?))) else {
                return vec![];
            };
            rows.flatten().collect()
        };
        let h = COLUMN_HALF;
        taken.extend(
            points("SELECT x, y FROM col WHERE level=?1")
                .into_iter()
                .map(|p| square((p.0 - h, p.1 - h), (p.0 + h, p.1 + h))),
        );
        let ids: Vec<i64> = {
            let st = m
                .sql()
                .prepare("SELECT id FROM stair WHERE level=?1 OR top_level=?1");
            st.ok()
                .and_then(|mut st| {
                    st.query_map([level], |r| r.get(0))
                        .ok()
                        .map(|r| r.flatten().collect())
                })
                .unwrap_or_default()
        };
        for id in ids {
            let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
            for p in m
                .stair_meshes(id)
                .unwrap_or_default()
                .iter()
                .flat_map(|x| &x.positions)
            {
                lo = (lo.0.min(p.x), lo.1.min(p.y));
                hi = (hi.0.max(p.x), hi.1.max(p.y));
            }
            if lo.0 <= hi.0 {
                taken.push(square(
                    (lo.0 - STAIR_FREE, lo.1 - STAIR_FREE),
                    (hi.0 + STAIR_FREE, hi.1 + STAIR_FREE),
                ));
            }
        }
        let mut uses: Vec<RoomKind> = vec![];
        if let Ok(mut st) = m.sql().prepare("SELECT id, name FROM room") {
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)));
            for (id, name) in rows.into_iter().flatten().flatten() {
                let a = Area {
                    room: Some(id),
                    label: String::new(),
                    name,
                    outer: vec![],
                    holes: vec![],
                    area: 0.0,
                    height: None,
                };
                uses.extend(use_of(m, &a));
            }
        }
        let count = |k: RoomKind| uses.iter().filter(|u| **u == k).count();
        Floor {
            openings,
            taken,
            lived_in: count(RoomKind::Living) > 0,
            many: count(RoomKind::Kitchen) > 1,
        }
    }

    /// The household a room belongs to: its unit, the house, or the room on its own.
    fn dwelling(&self, m: &Model, a: &Area) -> Option<u32> {
        let unit = a
            .room
            .and_then(|id| super::gen_import::prop(m, "room", id, super::gen_import::UNIT));
        match unit {
            Some(u) => Some(
                1 + u
                    .bytes()
                    .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)))
                    % 1_000_000,
            ),
            None if !self.lived_in => None,
            None if self.many => Some(2_000_000 + a.room.unwrap_or(0) as u32),
            None => Some(0),
        }
    }
}

/// One room furnished by the rules for its use: the pieces, and what they left out.
fn by_rules(
    m: &Model,
    level: i64,
    floor: &Floor,
    a: &Area,
    kind: RoomKind,
    dwell: &mut Dwellings,
) -> Result<(Vec<Put>, Vec<String>), String> {
    let height = a
        .height
        .unwrap_or_else(|| ceiling_z(m, level, a.outer.first().copied().unwrap_or_default()));
    let space = RoomSpace {
        ring: &a.outer,
        kind,
        name: &a.name,
        dwelling: floor.dwelling(m, a),
        height,
        openings: &floor.openings,
        taken: &floor.taken,
    };
    let got = fit_room(&space, dwell)?;
    let puts = got.fixtures.into_iter().map(|f| {
        // a wall-hung family looks along its local +y
        let (s, c) = f.rotation.sin_cos();
        Put {
            family: f.family.to_string(),
            ty: f.ty.to_string(),
            at: f.at,
            rot_deg: f.rotation.to_degrees(),
            facing: Some((-s, c)),
            free_z: (f.z > 1e-6).then_some(f.z),
            flow: None,
            drop: None,
        }
    });
    Ok((puts.collect(), got.issues))
}

/// The word of `set`: a room use the fit-out rules know.
fn set_word(s: &str) -> Result<RoomKind, String> {
    let w = s.trim().to_lowercase();
    RoomKind::ASKED
        .iter()
        .find(|x| **x == w)
        .and_then(|x| RoomKind::parse(x))
        .ok_or_else(|| {
            let rest: Vec<&str> = RoomKind::ASKED
                .iter()
                .copied()
                .filter(|x| !SETS.contains(x))
                .collect();
            format!(
                "set {s}: use one of {}, {}",
                SETS.join(", "),
                rest.join(", ")
            )
        })
}

/// `furnish`: the items of furniture in the rooms by their use, and a note per room.
pub fn furnish(
    m: &Model,
    known: &[Known],
    level: i64,
    f: &J,
) -> Result<(Vec<J>, Vec<RoomNote>), String> {
    if !f.is_object() {
        return Err(FURNISH_FORM.into());
    }
    let set = match f["set"].as_str() {
        None => None,
        Some(s) => Some(set_word(s)?),
    };
    let seats = match &f["seats"] {
        J::Null => None,
        x => Some(
            x.as_u64()
                .filter(|n| (1..=40).contains(n))
                .ok_or("seats must be a whole number from 1 to 40")? as usize,
        ),
    };
    let families: Vec<String> = match &f["families"] {
        J::Null => vec![],
        J::Array(a) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("families: library names as text; {FURNISH_FORM}"))
            })
            .collect::<Result<_, _>>()?,
        _ => {
            return Err(format!(
                "families must be a list of library names; {FURNISH_FORM}"
            ))
        }
    };
    let wall_word = f["wall"].as_str();
    let wall_ref: Option<(P, P)> = match wall_word.and_then(|w| w.trim().strip_prefix("wall:")) {
        None => None,
        Some(id) => {
            let id: i64 = id
                .trim()
                .parse()
                .map_err(|_| "wall:ID needs a number".to_string())?;
            let ends =
                m.sql()
                    .query_row("SELECT ax, ay, bx, by FROM wall WHERE id=?1", [id], |r| {
                        Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?)))
                    });
            Some(ends.map_err(|_| format!("no wall {id}"))?)
        }
    };
    let rooms = areas(m, level, &room_words(&f["rooms"])?)?;
    let door_pts = doors(m, level);
    // a wall, a seat count or named families are laid out as asked; a use alone follows the rules
    let asked = !families.is_empty() || wall_word.is_some() || seats.is_some();
    let floor = Floor::of(m, level);
    let mut dwell = Dwellings::default();
    let mut items = vec![];
    let mut notes = vec![];
    for a in &rooms {
        let kind = set.or_else(|| use_of(m, a));
        if let Some(k) = kind.filter(|_| !asked) {
            let (puts, left) = by_rules(m, level, &floor, a, k, &mut dwell)?;
            if !puts.is_empty() || !SETS.contains(&k.key()) {
                let open = k.circulation() || matches!(k, RoomKind::Stair | RoomKind::Lift);
                let note = match (puts.is_empty(), left.is_empty()) {
                    (_, false) => Some(format!("left out: {}", left.join("; "))),
                    (true, true) if open => Some(format!("a {} is kept free", k.key())),
                    (true, true) => Some(format!("no fit-out rule for {}: give families", k.key())),
                    (false, true) => None,
                };
                notes.push(RoomNote {
                    room: a.label.clone(),
                    placed: puts.len(),
                    note,
                });
                items.extend(puts.iter().map(Put::item));
                continue;
            }
        }
        let mut plan = Plan::new(
            a,
            door_pts
                .iter()
                .copied()
                .filter(|d| a.clearance(*d) < 0.6 || a.contains(*d))
                .collect(),
        );
        plan.north_deg = m.true_north_deg();
        let mut note = RoomNote {
            room: a.label.clone(),
            ..Default::default()
        };
        let along = |plan: &Plan| -> Result<(P, P, P, f64), String> {
            match (wall_ref, wall_word) {
                (Some((p, q)), _) => plan.wall_near(p, q).ok_or_else(|| {
                    format!(
                        "{} does not bound {}",
                        wall_word.unwrap_or_default(),
                        a.label
                    )
                }),
                (None, w) => plan.wall(w),
            }
        };
        let use_ = kind.map(|k| k.key()).or_else(|| set_of_name(&a.label));
        let result: Result<Vec<String>, String> = if !families.is_empty() {
            let names: Vec<&str> = families.iter().map(String::as_str).collect();
            let sizes = set_sizes(known, &names)?;
            along(&plan).map(|w| plan.row(w, &sizes, ROW_GAP))
        } else {
            match use_ {
                Some("office") => {
                    let s = set_sizes(known, &["Desk", "Chair"])?;
                    let n = plan.desks(&s[0], &s[1], 8.0);
                    Ok(if n == 0 { vec!["Desk".into()] } else { vec![] })
                }
                Some("meeting") => {
                    let s = set_sizes(known, &["Table", "Chair"])?;
                    let n = seats.unwrap_or_else(|| ((a.area / 2.5).floor() as usize).clamp(4, 12));
                    plan.meeting(&s[0], &s[1], n).map(|_| vec![])
                }
                Some("kitchen") => {
                    let s = set_sizes(known, &["Refrigerator", "Kitchen Counter", "Sink", "Dishwasher", "Cooker"])?;
                    along(&plan).map(|w| plan.row(w, &s, ROW_GAP))
                }
                Some("bedroom") => {
                    let s = set_sizes(known, &["Bedside Table", "Bed", "Bedside Table", "Wardrobe"])?;
                    along(&plan).map(|w| {
                        let mut miss = plan.row(w, &s[..3], 0.05);
                        let back = plan.walls().into_iter().find(|e| e.2 .0 * w.2 .0 + e.2 .1 * w.2 .1 < -0.7);
                        match back {
                            Some(b) => miss.extend(plan.row(b, &s[3..], ROW_GAP)),
                            None => miss.push("Wardrobe".into()),
                        }
                        miss
                    })
                }
                Some("living") => {
                    let s = set_sizes(known, &["Sofa", "Coffee Table", "TV Unit"])?;
                    along(&plan).map(|w| {
                        let mut miss = plan.row(w, &s[..1], ROW_GAP);
                        if let Some(sofa) = plan.puts.last().cloned().filter(|_| miss.is_empty()) {
                            let off = s[0].d / 2.0 + 0.45 + s[1].d / 2.0;
                            let c = (sofa.at.0 + w.2 .0 * off, sofa.at.1 + w.2 .1 * off);
                            if !plan.try_put(&s[1], c, sofa.rot_deg.to_radians()) {
                                miss.push(s[1].family.clone());
                            }
                        }
                        match plan.walls().into_iter().find(|e| e.2 .0 * w.2 .0 + e.2 .1 * w.2 .1 < -0.7) {
                            Some(b) => miss.extend(plan.row(b, &s[2..], ROW_GAP)),
                            None => miss.push(s[2].family.clone()),
                        }
                        miss
                    })
                }
                _ => Err("its use is not known from its name: give set, a room use (office, bath, classroom, ...), or families".to_string()),
            }
        };
        match result {
            Ok(missed) => {
                if !missed.is_empty() {
                    note.note = Some(format!(
                        "no room clear of walls, doors and other furniture for {}",
                        missed.join(", ")
                    ));
                }
            }
            Err(e) => note.note = Some(e),
        }
        note.placed = plan.puts.len();
        items.extend(plan.puts.iter().map(Put::item));
        notes.push(note);
    }
    Ok((items, notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_area(w: f64, h: f64) -> Area {
        Area {
            room: None,
            name: String::new(),
            label: "r".into(),
            outer: vec![(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)],
            holes: vec![],
            area: w * h,
            height: None,
        }
    }

    #[test]
    fn grid_keeps_the_area_per_item_and_the_wall_distance() {
        let a = rect_area(19.8, 11.8);
        let pts = grid(&a, 12f64.sqrt(), 1.0);
        assert!(pts.len() as f64 >= a.area / 12.0, "{}", pts.len());
        assert!(pts.iter().all(|p| a.clearance(*p) >= 1.0 - 1e-9));
        // a clearance larger than half a cell keeps the points off the walls all the same
        let pts = grid(&a, 2.0, 1.5);
        assert!(pts.iter().all(|p| a.clearance(*p) >= 1.5 - 1e-9), "{pts:?}");
        let xs: Vec<f64> = pts
            .iter()
            .filter(|p| (p.1 - pts[0].1).abs() < 1e-9)
            .map(|p| p.0)
            .collect();
        assert!(xs.windows(2).all(|w| w[1] - w[0] <= 2.0 + 1e-9), "{xs:?}");
    }

    #[test]
    fn fill_refuses_more_than_its_cap_and_names_the_way_out() {
        let hall = grid(&rect_area(100.0, 100.0), 0.3, 0.5);
        let e = over_cap(hall.len(), 0.3).expect("a 100 x 100 m hall at 0.3 m is over the cap");
        assert!(e.contains("spacing_m") && e.contains("5000"), "{e}");
        assert_eq!(
            over_cap(grid(&rect_area(19.8, 11.8), 12f64.sqrt(), 1.0).len(), 3.46),
            None
        );
        assert_eq!(over_cap(FILL_MAX, 1.0), None, "exactly the cap is allowed");
    }

    #[test]
    fn a_small_room_gets_one_item_in_the_middle() {
        let a = rect_area(1.5, 1.2);
        assert_eq!(grid(&a, 3.0, 1.0), vec![(0.75, 0.6)]);
    }

    #[test]
    fn room_words_find_rooms_by_number_name_or_plural() {
        assert!(names_room("offices", 1, "2.14", "Office"));
        assert!(names_room("office", 1, "", "Open office"));
        assert!(names_room("2.14", 1, "2.14", "Office"));
        assert!(names_room("room:7", 7, "", "Any"));
        assert!(!names_room("office", 1, "", "Meeting"));
        assert_eq!(set_of_name("Besprechung 3"), Some("meeting"));
        assert_eq!(set_of_name("Kitchen"), Some("kitchen"));
        assert_eq!(set_of_name("Corridor"), None);
    }

    fn size(f: &str, w: f64, d: f64) -> Size {
        Size {
            family: f.into(),
            ty: "t".into(),
            w,
            d,
            hosting: Hosting::Floor,
        }
    }

    #[test]
    fn a_row_stands_against_the_named_wall_facing_the_room() {
        let a = rect_area(8.0, 6.0);
        let mut p = Plan::new(&a, vec![(2.5, 0.0)]);
        let w = p.wall(Some("north")).unwrap();
        let missed = p.row(
            w,
            &[
                size("Sink", 0.6, 0.45),
                size("Fridge", 0.6, 0.65),
                size("Cooker", 0.6, 0.6),
            ],
            0.0,
        );
        assert!(missed.is_empty(), "{missed:?}");
        assert_eq!(p.puts.len(), 3);
        for q in &p.puts {
            assert!(q.at.1 > 5.0, "{q:?}");
            // front (local -y) turned to face south, into the room
            assert!(
                q.rot_deg.abs() < 1e-6 || (q.rot_deg.abs() - 360.0).abs() < 1e-6,
                "{q:?}"
            );
        }
        assert!(p.wall(Some("up")).is_err());
    }

    /// 8 x 6 room, true north turned 90 degrees counter-clockwise from plan +y: it points to plan -x,
    /// so the plan's west wall is the north one and the plan's north wall is the east one.
    #[test]
    fn the_named_wall_is_found_by_true_north() {
        let a = rect_area(8.0, 6.0);
        let mut p = Plan::new(&a, vec![]);
        p.north_deg = 90.0;
        let at = |p: &Plan, side| {
            let w = p.wall(Some(side)).unwrap();
            ((w.0 .0 + w.1 .0) / 2.0, (w.0 .1 + w.1 .1) / 2.0)
        };
        let (n, e) = (at(&p, "north"), at(&p, "east"));
        assert!(n.0 < 0.1 && (n.1 - 3.0).abs() < 1e-6, "{n:?}");
        assert!((e.0 - 4.0).abs() < 1e-6 && e.1 > 5.9, "{e:?}");
    }

    #[test]
    fn an_item_that_does_not_fit_leaves_the_rest_of_the_row_in_place() {
        let a = rect_area(8.0, 6.0);
        let mut p = Plan::new(&a, vec![]);
        let w = p.wall(Some("north")).unwrap();
        let missed = p.row(
            w,
            &[
                size("Sink", 0.6, 0.45),
                size("Long", 9.0, 0.5),
                size("Cooker", 0.6, 0.6),
            ],
            0.0,
        );
        assert_eq!(missed, ["Long"]);
        assert_eq!(p.puts.len(), 2, "the sink and the cooker stand");
    }

    #[test]
    fn a_spot_beside_an_item_is_free_and_one_over_it_is_not() {
        let busy = [((1.0, 1.0), (1.3, 1.3))];
        assert!(!is_free(&busy, (1.1, 1.1), 0.1));
        assert!(is_free(&busy, (2.0, 1.1), 0.1));
        assert!(is_free(&[], (1.1, 1.1), 0.1));
    }

    #[test]
    fn a_meeting_table_seats_the_number_asked_or_says_what_it_needs() {
        let a = rect_area(6.0, 4.0);
        let mut p = Plan::new(&a, vec![]);
        p.meeting(&size("Table", 1.6, 0.8), &size("Chair", 0.45, 0.5), 8)
            .unwrap();
        let chairs = p.puts.iter().filter(|q| q.family == "Chair").count();
        assert_eq!(chairs, 8);
        assert!(p.puts.iter().all(|q| a.contains(q.at)));
        let small = rect_area(2.5, 2.5);
        let mut p = Plan::new(&small, vec![]);
        let e = p
            .meeting(&size("Table", 1.6, 0.8), &size("Chair", 0.45, 0.5), 8)
            .unwrap_err();
        assert!(e.contains("fewer seats"), "{e}");
    }

    #[test]
    fn desks_keep_clear_of_the_door() {
        let a = rect_area(6.0, 4.0);
        let door = (0.0, 2.0);
        let mut p = Plan::new(&a, vec![door]);
        let n = p.desks(&size("Desk", 1.4, 0.7), &size("Chair", 0.45, 0.5), 8.0);
        assert!(n >= 2, "{n}");
        assert_eq!(p.puts.len(), 2 * n);
        assert!(p.taken.iter().all(|r| r.dist(door) >= DOOR_FREE));
    }
}
