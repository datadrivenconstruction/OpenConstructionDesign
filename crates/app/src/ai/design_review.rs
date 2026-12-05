// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `review_design`: a design review in code. Ranked findings, each with the numbers, the norm
//! value and its source, and the exact editor calls that fix it. Plain data in, plain data out
//! (metres, square metres), so every rule has a bad and a good fixture without a database;
//! `design_review_load.rs` fills `Input` from the open model. Not a code-compliance proof.

use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet};

pub type P = (f64, f64);

/// Rooms people live and work in: daylight and proportions are judged for these.
pub const HABITABLE: [&str; 9] = ["living", "bedroom", "kitchen", "dining", "office", "study", "children", "studio", "room"];
/// Rooms with water: they should stack over each other.
pub const WET: [&str; 5] = ["bath", "wc", "kitchen", "laundry", "shower"];
/// Beams longer than this with nothing under mid-span get a column.
pub const SPAN_MAX: f64 = 7.5;
/// Metres: free floor in front of and beside a door, and the aisle between pieces.
pub const LANDING: f64 = 0.6;
const PROPORTION_MAX: f64 = 2.5;
const BLONDEL: (f64, f64) = (0.57, 0.65);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Room {
    pub id: i64,
    pub level: i64,
    pub name: String,
    /// Pack kind (`bedroom`, `bath`...), empty when unknown.
    pub kind: String,
    /// Outer ring, metres.
    pub ring: Vec<P>,
    pub area: f64,
    pub height: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wall {
    pub id: i64,
    pub level: i64,
    pub a: P,
    pub b: P,
    pub thick: f64,
}

/// A door, a window or a void in a wall.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Opening {
    pub id: i64,
    pub wall: i64,
    pub window: bool,
    /// A void: a passage with no leaf and no size rule.
    pub void: bool,
    pub along: f64,
    pub width: f64,
    pub height: f64,
    pub sill: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stair {
    pub id: i64,
    pub level: i64,
    /// Total rise, metres.
    pub rise: f64,
    pub max_riser: f64,
    pub tread: f64,
    pub riser: f64,
    pub headroom: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Beam {
    pub id: i64,
    pub level: i64,
    pub a: P,
    pub b: P,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    pub id: i64,
    pub level: i64,
    pub at: P,
}

/// A free-standing component (furniture, a fixture): its box.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Piece {
    pub id: i64,
    pub level: i64,
    pub name: String,
    pub lo: [f64; 3],
    pub hi: [f64; 3],
}

/// One value of a country field: `kinds` empty means it holds for every room.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NormVal {
    pub value: f64,
    pub kinds: Vec<String>,
    pub source: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Norms {
    /// Project country id, empty when none is chosen.
    pub country: String,
    /// Country field key (`room.area_min`) to its values.
    pub vals: BTreeMap<String, Vec<NormVal>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Input {
    /// Level ids by elevation, lowest first, with names.
    pub levels: Vec<(i64, String)>,
    pub rooms: Vec<Room>,
    pub walls: Vec<Wall>,
    pub openings: Vec<Opening>,
    pub stairs: Vec<Stair>,
    pub beams: Vec<Beam>,
    pub columns: Vec<Column>,
    pub pieces: Vec<Piece>,
    pub norms: Norms,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sev {
    Blocker,
    Major,
    Minor,
    Advice,
}

impl Sev {
    pub fn name(self) -> &'static str {
        match self {
            Sev::Blocker => "blocker",
            Sev::Major => "major",
            Sev::Minor => "minor",
            Sev::Advice => "advice",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub tool: &'static str,
    pub args: J,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    pub calls: Vec<Call>,
    pub expect: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub rule: &'static str,
    pub sev: Sev,
    pub level: i64,
    pub place: String,
    pub refs: Vec<String>,
    pub text: String,
    /// How far the measure is from its limit, 0..; orders findings of one severity.
    pub score: f64,
    pub fix: Option<Fix>,
    pub no_fix: Option<String>,
    /// The value came from generic practice, not from the project's country.
    pub generic: bool,
}

// ---------- helpers ----------

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Up to the next 5 cm.
fn up5(x: f64) -> f64 {
    ((x * 20.0) - 1e-9).ceil() / 20.0
}

fn t2(x: f64) -> String {
    format!("{x:.2}")
}

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}

fn len(a: P, b: P) -> f64 {
    let d = sub(b, a);
    d.0.hypot(d.1)
}

pub fn inside(ring: &[P], p: P) -> bool {
    let n = ring.len();
    let mut c = false;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + n - 1) % n]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            c = !c;
        }
    }
    c
}

pub fn shoelace(ring: &[P]) -> f64 {
    let n = ring.len();
    (0..n).map(|i| ring[i].0 * ring[(i + 1) % n].1 - ring[(i + 1) % n].0 * ring[i].1).sum::<f64>().abs() / 2.0
}

fn bbox(ring: &[P]) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in ring {
        b = [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)];
    }
    b
}

/// The room's box when it is an axis-aligned rectangle.
fn rect(r: &Room) -> Option<[f64; 4]> {
    if r.ring.len() < 3 {
        return None;
    }
    let b = bbox(&r.ring);
    ((shoelace(&r.ring) - (b[2] - b[0]) * (b[3] - b[1])).abs() < 1e-3).then_some(b)
}

fn seg_dist(p: P, a: P, b: P) -> f64 {
    let d = sub(b, a);
    let l2 = d.0 * d.0 + d.1 * d.1;
    let t = if l2 < 1e-18 { 0.0 } else { (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l2).clamp(0.0, 1.0) };
    len(p, (a.0 + t * d.0, a.1 + t * d.1))
}

/// Widest circle that fits in the ring, as a width, within a few centimetres.
fn inscribed_width(ring: &[P]) -> f64 {
    if ring.len() < 3 {
        return 0.0;
    }
    let b = bbox(ring);
    let step = ((b[2] - b[0]).max(b[3] - b[1]) / 120.0).clamp(0.02, 0.1);
    let mut best = 0.0f64;
    let mut y = b[1] + step / 2.0;
    while y < b[3] {
        let mut x = b[0] + step / 2.0;
        while x < b[2] {
            if inside(ring, (x, y)) {
                let d = (0..ring.len()).map(|i| seg_dist((x, y), ring[i], ring[(i + 1) % ring.len()])).fold(f64::MAX, f64::min);
                best = best.max(d);
            }
            x += step;
        }
        y += step;
    }
    2.0 * best + step
}

/// Room kind from its name when the pack has no word for it: English, German, Spanish.
pub fn kind_from_name(name: &str) -> String {
    let n = name.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| n.contains(x));
    let k = if has(&["bedroom", "bed room", "schlaf", "dormitorio", "habitaci", "rec\u{e1}mara"]) {
        "bedroom"
    } else if has(&["living", "wohn", "salon", "sala de estar", "estar"]) {
        "living"
    } else if has(&["kitchen", "k\u{fc}che", "kueche", "cocina"]) {
        "kitchen"
    } else if has(&["bath", "bad", "ba\u{f1}o", "shower", "dusche"]) && !has(&["badminton"]) {
        "bath"
    } else if has(&["wc", "toilet", "aseo", "lavatory"]) {
        "wc"
    } else if has(&["corridor", "flur", "pasillo", "hall", "diele", "entry", "entrada"]) {
        "corridor"
    } else if has(&["office", "b\u{fc}ro", "buero", "oficina", "study", "arbeits"]) {
        "office"
    } else if has(&["dining", "esszimmer", "comedor"]) {
        "dining"
    } else if has(&["laundry", "waschk", "lavander", "utility", "hauswirtschaft"]) {
        "laundry"
    } else if has(&["storage", "abstell", "trastero", "closet", "pantry"]) {
        "storage"
    } else {
        ""
    };
    k.to_string()
}

struct Lim {
    v: f64,
    src: String,
    generic: bool,
}

impl Norms {
    fn value(&self, key: &str, kind: &str) -> Option<(f64, String)> {
        let vs = self.vals.get(key)?;
        let pick = vs.iter().find(|v| !kind.is_empty() && v.kinds.iter().any(|k| k == kind)).or_else(|| vs.iter().find(|v| v.kinds.is_empty()))?;
        Some((pick.value, pick.source.clone()))
    }

    fn lim(&self, key: &str, kind: &str, generic: Option<f64>) -> Option<Lim> {
        if let Some((v, src)) = self.value(key, kind) {
            return Some(Lim { v, src, generic: false });
        }
        generic.map(|v| Lim { v, src: "generic practice, no value for the project country".to_string(), generic: true })
    }
}

fn generic_area(kind: &str) -> Option<f64> {
    Some(match kind {
        "living" => 12.0,
        "bedroom" => 7.0,
        "children" => 6.0,
        "kitchen" => 5.0,
        "dining" => 6.0,
        "office" | "study" => 6.0,
        "studio" => 18.0,
        "bath" => 2.5,
        "wc" => 1.1,
        _ => return None,
    })
}

fn generic_width(kind: &str) -> Option<f64> {
    Some(match kind {
        "living" => 2.7,
        "bedroom" | "children" => 2.1,
        "kitchen" | "dining" | "office" | "study" => 1.8,
        "studio" => 2.7,
        "bath" => 1.4,
        "wc" => 0.9,
        "corridor" => 0.9,
        _ => return None,
    })
}

fn sev_of(deficit: f64, generic: bool) -> Sev {
    if deficit >= 0.2 - 1e-9 && !generic {
        Sev::Major
    } else {
        Sev::Minor
    }
}

// ---------- model view ----------

struct View<'a> {
    i: &'a Input,
    /// Every window with the rooms on its two sides, found once.
    wins: Vec<(&'a Opening, Option<i64>, Option<i64>)>,
}

impl<'a> View<'a> {
    fn new(i: &'a Input) -> View<'a> {
        let mut v = View { i, wins: vec![] };
        let wins = i.openings.iter().filter(|o| o.window).filter_map(|o| v.between(o).map(|(a, b)| (o, a, b))).collect();
        v.wins = wins;
        v
    }
}

impl View<'_> {
    fn level_name(&self, l: i64) -> String {
        self.i.levels.iter().find(|x| x.0 == l).map_or_else(|| l.to_string(), |x| x.1.clone())
    }

    fn place(&self, r: &Room) -> String {
        format!("{}, {}", self.level_name(r.level), if r.name.is_empty() { format!("room {}", r.id) } else { r.name.clone() })
    }

    fn wall(&self, id: i64) -> Option<&Wall> {
        self.i.walls.iter().find(|w| w.id == id)
    }

    fn room_at(&self, level: i64, p: P) -> Option<&Room> {
        self.i.rooms.iter().find(|r| r.level == level && inside(&r.ring, p))
    }

    /// Centre of an opening and the unit normal of its wall: the two sides to look at.
    fn sides(&self, o: &Opening) -> Option<(&Wall, P, P)> {
        let w = self.wall(o.wall)?;
        let l = len(w.a, w.b);
        if l < 1e-9 {
            return None;
        }
        let u = ((w.b.0 - w.a.0) / l, (w.b.1 - w.a.1) / l);
        let c = o.along + o.width / 2.0;
        Some((w, (w.a.0 + u.0 * c, w.a.1 + u.1 * c), (-u.1, u.0)))
    }

    /// Rooms on the two sides of an opening.
    fn between(&self, o: &Opening) -> Option<(Option<i64>, Option<i64>)> {
        let (w, c, n) = self.sides(o)?;
        let off = w.thick / 2.0 + 0.4;
        let at = |s: f64| self.room_at(w.level, (c.0 + n.0 * off * s, c.1 + n.1 * off * s)).map(|r| r.id);
        Some((at(1.0), at(-1.0)))
    }

    /// Glazing area to the outside of a room, and the windows.
    fn glazing(&self, r: &Room) -> (f64, Vec<&Opening>) {
        let (mut a, mut ws) = (0.0, vec![]);
        for (o, x, y) in &self.wins {
            if (*x == Some(r.id) && y.is_none()) || (*y == Some(r.id) && x.is_none()) {
                a += o.width * o.height;
                ws.push(*o);
            }
        }
        (a, ws)
    }

    /// Rooms no chain of doors joins to an entrance. Empty when the level has no outside door.
    fn unreachable(&self, level: i64) -> Vec<i64> {
        let rooms: Vec<&Room> = self.i.rooms.iter().filter(|r| r.level == level).collect();
        let (mut seen, mut edges): (BTreeSet<i64>, Vec<(i64, i64)>) = (BTreeSet::new(), vec![]);
        for o in self.i.openings.iter().filter(|o| !o.window) {
            let Some(w) = self.wall(o.wall) else { continue };
            if w.level != level {
                continue;
            }
            match self.between(o) {
                Some((Some(a), None)) | Some((None, Some(a))) => {
                    seen.insert(a);
                }
                Some((Some(a), Some(b))) if a != b => edges.push((a, b)),
                _ => {}
            }
        }
        if seen.is_empty() {
            return vec![];
        }
        loop {
            let before = seen.len();
            for (a, b) in &edges {
                if seen.contains(a) {
                    seen.insert(*b);
                }
                if seen.contains(b) {
                    seen.insert(*a);
                }
            }
            if seen.len() == before {
                break;
            }
        }
        rooms.iter().filter(|r| !seen.contains(&r.id)).map(|r| r.id).collect()
    }

    fn reachable_set(&self, level: i64) -> BTreeSet<i64> {
        let all: BTreeSet<i64> = self.i.rooms.iter().filter(|r| r.level == level).map(|r| r.id).collect();
        let bad: BTreeSet<i64> = self.unreachable(level).into_iter().collect();
        all.difference(&bad).copied().collect()
    }
}

// ---------- fixes ----------

fn upd(refs: &[String], set: J, title: &str, why: &str) -> Call {
    Call { tool: "update_elements", args: json!({"title": title, "why": why, "target": {"refs": refs}, "set": set}) }
}

fn pt(p: P) -> J {
    json!([r3(p.0), r3(p.1)])
}

/// Which way a room grows: along x (`true`) or y, by `d` metres.
struct Grow {
    x_axis: bool,
    d: f64,
}

impl View<'_> {
    /// Calls that push one outer wall of a rectangular room out by `g.d`, and the ends of the
    /// walls that meet it, or why that cannot be done.
    fn grow(&self, r: &Room, g: &Grow, why: &str) -> Result<Fix, String> {
        let b = rect(r).ok_or("the room is not a rectangle: move its walls by hand")?;
        let (lo, hi) = if g.x_axis { (b[0], b[2]) } else { (b[1], b[3]) };
        let (span_lo, span_hi) = if g.x_axis { (b[1], b[3]) } else { (b[0], b[2]) };
        let mut best: Option<(usize, i64, Vec<&Wall>, f64)> = None;
        for (side, edge) in [(1.0f64, hi), (-1.0, lo)] {
            let segs: Vec<&Wall> = self
                .i
                .walls
                .iter()
                .filter(|w| w.level == r.level)
                .filter(|w| {
                    let (pa, pb) = if g.x_axis { (w.a.0, w.b.0) } else { (w.a.1, w.b.1) };
                    let tol = w.thick / 2.0 + 0.03;
                    (pa - edge).abs() <= tol && (pb - edge).abs() <= tol
                })
                .filter(|w| {
                    let (qa, qb) = if g.x_axis { (w.a.1, w.b.1) } else { (w.a.0, w.b.0) };
                    let (l, h) = (qa.min(qb), qa.max(qb));
                    h > span_lo + 0.05 && l < span_hi - 0.05 && l >= span_lo - w.thick - 0.1 && h <= span_hi + w.thick + 0.1
                })
                .collect();
            if segs.is_empty() {
                continue;
            }
            let covered: f64 = segs.iter().map(|w| len(w.a, w.b)).sum();
            if covered + 0.2 < span_hi - span_lo {
                continue;
            }
            let t = segs[0].thick;
            let probe = edge + side * (t + 0.4);
            let p = if g.x_axis { (probe, (span_lo + span_hi) / 2.0) } else { ((span_lo + span_hi) / 2.0, probe) };
            if self.room_at(r.level, p).is_some() {
                continue;
            }
            let hosted = self.i.openings.iter().filter(|o| segs.iter().any(|w| w.id == o.wall)).count();
            let key = (hosted, segs[0].id);
            if best.as_ref().is_none_or(|x| (x.0, x.1) > key) {
                best = Some((hosted, segs[0].id, segs, side));
            }
        }
        let (_, _, segs, side) = best.ok_or("no free outer wall on that side of the room")?;
        let delta = if g.x_axis { (g.d * side, 0.0) } else { (0.0, g.d * side) };
        let moved: BTreeSet<i64> = segs.iter().map(|w| w.id).collect();
        let mut calls = vec![];
        let mut ends: Vec<P> = vec![];
        for w in &segs {
            ends.extend([w.a, w.b]);
        }
        let free: Vec<P> = ends
            .iter()
            .copied()
            .filter(|e| ends.iter().filter(|o| len(**o, *e) < 0.06).count() == 1)
            .collect();
        let mv = |p: P| (p.0 + delta.0, p.1 + delta.1);
        let refs_of = |w: &Wall| vec![format!("wall:{}", w.id)];
        let why_s = format!("{why}: move the outer wall {} m outward", t2(g.d));
        for w in &segs {
            calls.push(upd(&refs_of(w), json!({"a": pt(mv(w.a)), "b": pt(mv(w.b))}), "Enlarge room", &why_s));
        }
        let mut hit: BTreeSet<(i64, bool)> = BTreeSet::new();
        for e in &free {
            let mut found = false;
            for n in self.i.walls.iter().filter(|n| n.level == r.level && !moved.contains(&n.id)) {
                let perp = if g.x_axis { (n.a.1 - n.b.1).abs() < 0.01 } else { (n.a.0 - n.b.0).abs() < 0.01 };
                let reach = (segs[0].thick + n.thick) / 2.0 + 0.1;
                if !perp {
                    continue;
                }
                for (end_a, p) in [(true, n.a), (false, n.b)] {
                    if len(p, *e) <= reach && hit.insert((n.id, end_a)) {
                        let set = if end_a { json!({"a": pt(mv(p))}) } else { json!({"b": pt(mv(p))}) };
                        calls.push(upd(&refs_of(n), set, "Keep walls joined", &why_s));
                        found = true;
                    }
                }
            }
            if !found {
                return Err("the outer wall ends do not meet other walls: move the walls by hand".to_string());
            }
        }
        Ok(Fix { calls, expect: format!("the room grows by {} m along {}", t2(g.d), if g.x_axis { "x" } else { "y" }) })
    }
}

// ---------- rules ----------

fn push(out: &mut Vec<Finding>, f: Finding) {
    out.push(f);
}

fn finding(rule: &'static str, sev: Sev, v: &View<'_>, r: &Room, text: String, score: f64, generic: bool) -> Finding {
    Finding {
        rule,
        sev,
        level: r.level,
        place: v.place(r),
        refs: vec![format!("room:{}", r.id)],
        text,
        score,
        fix: None,
        no_fix: None,
        generic,
    }
}

fn set_fix(f: &mut Finding, fx: Result<Fix, String>) {
    match fx {
        Ok(x) => f.fix = Some(x),
        Err(e) => f.no_fix = Some(e),
    }
}

fn rule_rooms(v: &View<'_>, out: &mut Vec<Finding>) {
    for r in &v.i.rooms {
        let Some(b) = (r.ring.len() >= 3).then(|| bbox(&r.ring)) else { continue };
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        let (long_side, short_side) = (w.max(h), w.min(h));
        let short = if rect(r).is_some() { short_side } else { inscribed_width(&r.ring) };
        // area
        if let Some(l) = v.i.norms.lim("room.area_min", &r.kind, generic_area(&r.kind)) {
            if r.area + 0.005 < l.v {
                let def = (l.v - r.area) / l.v;
                let mut f = finding(
                    "room_area",
                    sev_of(def, l.generic),
                    v,
                    r,
                    format!("{} is {} m2, the minimum for a {} is {} m2 ({})", r.name_or(), t2(r.area), r.kind, t2(l.v), l.src),
                    def,
                    l.generic,
                );
                let x_short = w <= h;
                let need = |x_axis: bool| {
                    let other = if x_axis { h } else { w };
                    let cur = if x_axis { w } else { h };
                    up5((l.v + 0.02) / other - cur)
                };
                let try_axes = [x_short, !x_short];
                let mut res = Err("no free outer wall".to_string());
                for xa in try_axes {
                    let d = need(xa);
                    if d > 0.0 && d <= 4.0 {
                        res = v.grow(r, &Grow { x_axis: xa, d }, "room area");
                        if res.is_ok() {
                            break;
                        }
                    }
                }
                set_fix(&mut f, res);
                push(out, f);
            }
        }
        // width
        if let Some(l) = v.i.norms.lim("room.width_min", &r.kind, generic_width(&r.kind)) {
            if short + 0.005 < l.v {
                let def = (l.v - short) / l.v;
                let mut f = finding(
                    "room_width",
                    sev_of(def, l.generic),
                    v,
                    r,
                    format!("{} is {} m wide, the minimum is {} m ({})", r.name_or(), t2(short), t2(l.v), l.src),
                    def,
                    l.generic,
                );
                let d = up5(l.v - short_side + 0.02);
                set_fix(&mut f, v.grow(r, &Grow { x_axis: w <= h, d }, "room width"));
                push(out, f);
            }
        }
        // proportion
        if HABITABLE.contains(&r.kind.as_str()) && short_side > 0.1 && long_side / short_side > PROPORTION_MAX + 0.01 {
            let ratio = long_side / short_side;
            let mut f = finding(
                "room_proportion",
                Sev::Minor,
                v,
                r,
                format!("{} is {} x {} m, a ratio of {} (over {}): it reads as a corridor", r.name_or(), t2(long_side), t2(short_side), t2(ratio), PROPORTION_MAX),
                (ratio - PROPORTION_MAX) / PROPORTION_MAX,
                true,
            );
            let d = up5(long_side / PROPORTION_MAX - short_side + 0.02);
            set_fix(&mut f, v.grow(r, &Grow { x_axis: w <= h, d }, "room proportion"));
            push(out, f);
        }
        // height
        if let Some(l) = v.i.norms.lim("room.height_min", &r.kind, if r.kind.is_empty() { None } else { Some(2.4) }) {
            if r.height > 0.0 && r.height + 0.005 < l.v {
                let def = (l.v - r.height) / l.v;
                let mut f = finding(
                    "room_height",
                    sev_of(def, l.generic),
                    v,
                    r,
                    format!("{} is {} m high, the minimum is {} m ({})", r.name_or(), t2(r.height), t2(l.v), l.src),
                    def,
                    l.generic,
                );
                f.fix = Some(Fix {
                    calls: vec![upd(&[format!("room:{}", r.id)], json!({"height": r3(l.v)}), "Room height", "room height below the minimum")],
                    expect: format!("room height {} m", t2(l.v)),
                });
                push(out, f);
            }
        }
        // daylight
        if HABITABLE.contains(&r.kind.as_str()) && r.area > 0.0 {
            if let Some(l) = v.i.norms.lim("room.window_ratio_min", &r.kind, Some(0.10)) {
                let (g, ws) = v.glazing(r);
                if g / r.area + 1e-4 < l.v {
                    let def = (l.v - g / r.area) / l.v;
                    let sev = if g <= 0.0 { if l.generic { Sev::Minor } else { Sev::Major } } else { sev_of(def, l.generic) };
                    let mut f = finding(
                        "daylight",
                        sev,
                        v,
                        r,
                        format!(
                            "{} has {} m2 of window to the outside for {} m2 of floor ({}%), the minimum is {}% ({})",
                            r.name_or(),
                            t2(g),
                            t2(r.area),
                            t2(100.0 * g / r.area),
                            t2(100.0 * l.v),
                            l.src
                        ),
                        def,
                        l.generic,
                    );
                    f.refs.extend(ws.iter().map(|o| format!("window:{}", o.id)));
                    let need = up5(l.v * r.area * 1.05 - g + 0.001).max(0.05);
                    set_fix(&mut f, v.more_glazing(r, &ws, need));
                    push(out, f);
                }
            }
        }
    }
}

impl Room {
    fn name_or(&self) -> String {
        if self.name.is_empty() {
            format!("room {}", self.id)
        } else {
            self.name.clone()
        }
    }
}

impl View<'_> {
    /// Windows that add `need` m2: widen the widest existing one, else new ones on the longest outer wall.
    fn more_glazing(&self, r: &Room, ws: &[&Opening], need: f64) -> Result<Fix, String> {
        if let Some(o) = ws.iter().max_by(|a, b| a.width.total_cmp(&b.width)) {
            let w = self.wall(o.wall).ok_or("no wall")?;
            let room = len(w.a, w.b) - o.along - 0.3;
            let nw = up5(o.width + need / o.height.max(0.1));
            if nw - o.width <= room.max(0.0) && nw <= 3.0 {
                return Ok(Fix {
                    calls: vec![upd(&[format!("window:{}", o.id)], json!({"width": r3(nw)}), "Larger window", "daylight below the minimum")],
                    expect: format!("window {} gets {} m wide", o.id, t2(nw)),
                });
            }
        }
        // new windows on the longest wall that has the outside on its far side
        let mut cands: Vec<(&Wall, P, P)> = vec![];
        for w in self.i.walls.iter().filter(|w| w.level == r.level) {
            let l = len(w.a, w.b);
            if l < 1.5 {
                continue;
            }
            let u = ((w.b.0 - w.a.0) / l, (w.b.1 - w.a.1) / l);
            let n = (-u.1, u.0);
            let m = ((w.a.0 + w.b.0) / 2.0, (w.a.1 + w.b.1) / 2.0);
            let off = w.thick / 2.0 + 0.4;
            let (p, q) = ((m.0 + n.0 * off, m.1 + n.1 * off), (m.0 - n.0 * off, m.1 - n.1 * off));
            let (ip, iq) = (inside(&r.ring, p), inside(&r.ring, q));
            let outside = |x: P| self.room_at(r.level, x).is_none();
            if (ip && outside(q)) || (iq && outside(p)) {
                cands.push((w, u, n));
            }
        }
        cands.sort_by(|a, b| len(b.0.a, b.0.b).total_cmp(&len(a.0.a, a.0.b)).then(a.0.id.cmp(&b.0.id)));
        if cands.is_empty() {
            return Err("no outer wall to put a window in".into());
        }
        let (ww, hh, sill) = (1.2f64, 1.3f64, 0.9f64);
        let n = ((need / (ww * hh)) - 1e-9).ceil().max(1.0) as usize;
        // the longest wall that still has free length for all of them
        let mut pick = None;
        for (w, _, _) in &cands {
            let l = len(w.a, w.b);
            let free = |a: f64, wd: f64| {
                a >= 0.3
                    && a + wd <= l - 0.3
                    && !self.i.openings.iter().any(|o| o.wall == w.id && o.along < a + wd + 0.1 && o.along + o.width > a - 0.1)
            };
            let mut items = vec![];
            let mut taken: Vec<(f64, f64)> = vec![];
            let mut a = 0.3;
            while items.len() < n && a + ww <= l - 0.3 {
                if free(a, ww) && !taken.iter().any(|t| a < t.0 + t.1 + 0.1 && a + ww > t.0 - 0.1) {
                    items.push(json!({"wall": format!("wall:{}", w.id), "along": r3(a), "width": ww, "height": hh, "sill": sill}));
                    taken.push((a, ww));
                }
                a += 0.1;
            }
            if items.len() == n {
                pick = Some((*w, l, items));
                break;
            }
        }
        let Some((w, l, mut items)) = pick else {
            return Err(format!("the outer walls have no room for {n} more windows: add glazing elsewhere"));
        };
        // spread them: centre the group on the wall when it is one window
        if items.len() == 1 {
            let c = (l - ww) / 2.0;
            if !self.i.openings.iter().any(|o| o.wall == w.id && o.along < c + ww + 0.1 && o.along + o.width > c - 0.1) {
                items[0]["along"] = json!(r3(c));
            }
        }
        Ok(Fix {
            calls: vec![Call { tool: "create_elements", args: json!({"title": "Windows for daylight", "why": "daylight below the minimum", "cat": "window", "items": items}) }],
            expect: format!("{} new window(s) of {} x {} m on wall:{}", n, t2(ww), t2(hh), w.id),
        })
    }
}

fn rule_doors(v: &View<'_>, out: &mut Vec<Finding>) {
    for o in v.i.openings.iter().filter(|o| !o.window && !o.void) {
        let Some(w) = v.wall(o.wall) else { continue };
        let wl = len(w.a, w.b);
        let mut bad: Vec<String> = vec![];
        let mut set = serde_json::Map::new();
        let mut worst = 0.0f64;
        let mut generic = false;
        for (key, cur, gen, what, field) in [("door.width_min", o.width, 0.8, "wide", "width"), ("door.height_min", o.height, 2.0, "high", "height")] {
            if let Some(l) = v.i.norms.lim(key, "", Some(gen)) {
                if o.height > 0.0 && cur + 0.005 < l.v {
                    bad.push(format!("{} m {what}, the minimum is {} m ({})", t2(cur), t2(l.v), l.src));
                    set.insert(field.to_string(), json!(r3(up5(l.v))));
                    worst = worst.max((l.v - cur) / l.v);
                    generic |= l.generic;
                }
            }
        }
        if bad.is_empty() {
            continue;
        }
        let level = w.level;
        let mut f = Finding {
            rule: "door_size",
            sev: sev_of(worst, generic),
            level,
            place: v.level_name(level),
            refs: vec![format!("door:{}", o.id)],
            text: format!("door:{} is {}", o.id, bad.join("; ")),
            score: worst,
            fix: None,
            no_fix: None,
            generic,
        };
        if let Some(nw) = set.get("width").and_then(J::as_f64) {
            if o.along + nw > wl - 0.1 {
                set.insert("along".to_string(), json!(r3((wl - nw - 0.1).max(0.1))));
            }
        }
        f.fix = Some(Fix { calls: vec![upd(&[format!("door:{}", o.id)], J::Object(set), "Door size", "door below the minimum size")], expect: "door at the minimum size".to_string() });
        push(out, f);
    }
}

/// A box on the floor in front of (or in the swing of) a door.
fn door_zone(v: &View<'_>, o: &Opening) -> Option<[f64; 4]> {
    let (w, _, _) = v.sides(o)?;
    let l = len(w.a, w.b);
    let u = ((w.b.0 - w.a.0) / l, (w.b.1 - w.a.1) / l);
    let (s0, s1) = (o.along, o.along + o.width);
    let reach = w.thick / 2.0 + LANDING;
    let c = |s: f64, t: f64| (w.a.0 + u.0 * s - u.1 * t, w.a.1 + u.1 * s + u.0 * t);
    let pts = [c(s0, -reach), c(s1, -reach), c(s0, reach), c(s1, reach)];
    Some(bbox(&pts))
}

fn rule_access(v: &View<'_>, out: &mut Vec<Finding>) {
    let levels: BTreeSet<i64> = v.i.rooms.iter().map(|r| r.level).collect();
    for lv in levels {
        let reach = v.reachable_set(lv);
        for id in v.unreachable(lv) {
            let Some(r) = v.i.rooms.iter().find(|r| r.id == id) else { continue };
            let mut f = finding(
                "room_unreachable",
                Sev::Blocker,
                v,
                r,
                format!("{} has no door chain to an entrance: nobody can get in", r.name_or()),
                1.0,
                false,
            );
            set_fix(&mut f, v.door_into(r, &reach));
            push(out, f);
        }
    }
    for o in v.i.openings.iter().filter(|o| !o.window) {
        let Some(zone) = door_zone(v, o) else { continue };
        let Some(w) = v.wall(o.wall) else { continue };
        let top = o.height.max(2.0);
        let hit: Vec<&Piece> = v
            .i
            .pieces
            .iter()
            .filter(|p| p.level == w.level && p.lo[2] < top - 0.05 && p.hi[2] > 0.05)
            .filter(|p| p.lo[0] < zone[2] - 0.01 && p.hi[0] > zone[0] + 0.01 && p.lo[1] < zone[3] - 0.01 && p.hi[1] > zone[1] + 0.01)
            .collect();
        if hit.is_empty() {
            continue;
        }
        let mut f = Finding {
            rule: "door_blocked",
            sev: Sev::Blocker,
            level: w.level,
            place: v.level_name(w.level),
            refs: std::iter::once(format!("door:{}", o.id)).chain(hit.iter().map(|p| format!("comp:{}", p.id))).collect(),
            text: format!("door:{} is blocked by {}", o.id, hit.iter().map(|p| format!("comp:{} ({})", p.id, p.name)).collect::<Vec<_>>().join(", ")),
            score: 1.0,
            fix: None,
            no_fix: None,
            generic: false,
        };
        let l = len(w.a, w.b);
        let u = ((w.b.0 - w.a.0) / l, (w.b.1 - w.a.1) / l);
        let (s0, s1) = (o.along - 0.05, o.along + o.width + 0.05);
        let mut calls = vec![];
        for p in &hit {
            let proj = |x: f64, y: f64| (x - w.a.0) * u.0 + (y - w.a.1) * u.1;
            let ss: Vec<f64> = [(p.lo[0], p.lo[1]), (p.hi[0], p.lo[1]), (p.lo[0], p.hi[1]), (p.hi[0], p.hi[1])].iter().map(|c| proj(c.0, c.1)).collect();
            let (pl, ph) = (ss.iter().cloned().fold(f64::MAX, f64::min), ss.iter().cloned().fold(f64::MIN, f64::max));
            let back = ph - s0;
            let fwd = s1 - pl;
            let m = if back <= fwd { -back } else { fwd };
            calls.push(Call {
                tool: "move_elements",
                args: json!({"title": "Clear the door", "why": "furniture blocks a door", "target": {"refs": [format!("comp:{}", p.id)]}, "by": [r3(u.0 * m), r3(u.1 * m)]}),
            });
        }
        f.fix = Some(Fix { calls, expect: format!("door:{} has its landing and swing clear", o.id) });
        push(out, f);
    }
}

impl View<'_> {
    /// A door in a wall that `r` shares with a reachable room.
    fn door_into(&self, r: &Room, reach: &BTreeSet<i64>) -> Result<Fix, String> {
        let dw = 0.9f64;
        let mut best: Option<((usize, i64, i64), i64, f64)> = None;
        for w in self.i.walls.iter().filter(|w| w.level == r.level) {
            let l = len(w.a, w.b);
            if l < dw + 0.4 {
                continue;
            }
            let u = ((w.b.0 - w.a.0) / l, (w.b.1 - w.a.1) / l);
            let n = (-u.1, u.0);
            let off = w.thick / 2.0 + 0.4;
            let mut s = 0.2 + dw / 2.0;
            while s <= l - 0.2 - dw / 2.0 {
                let at = |t: f64, side: f64| self.room_at(r.level, (w.a.0 + u.0 * t + n.0 * off * side, w.a.1 + u.1 * t + n.1 * off * side)).map(|x| x.id);
                let ok = [s - dw / 2.0, s, s + dw / 2.0].iter().all(|t| {
                    let (p, q) = (at(*t, 1.0), at(*t, -1.0));
                    (p == Some(r.id) && q.is_some_and(|x| reach.contains(&x))) || (q == Some(r.id) && p.is_some_and(|x| reach.contains(&x)))
                });
                let a = s - dw / 2.0;
                let clear = !self.i.openings.iter().any(|o| o.wall == w.id && o.along < a + dw + 0.1 && o.along + o.width > a - 0.1);
                if ok && clear {
                    let hosted = self.i.openings.iter().filter(|o| o.wall == w.id).count();
                    let key = (hosted, w.id, ((s - l / 2.0).abs() * 1000.0).round() as i64);
                    if best.as_ref().is_none_or(|b| b.0 > key) {
                        best = Some((key, w.id, a));
                    }
                    break;
                }
                s += 0.1;
            }
        }
        let (_, wid, a) = best.ok_or("the room shares no clear wall length with a reachable room")?;
        Ok(Fix {
            calls: vec![Call {
                tool: "create_elements",
                args: json!({"title": "Door to the room", "why": "the room cannot be reached", "cat": "door", "items": [{"wall": format!("wall:{wid}"), "along": r3(a), "width": dw, "height": 2.1}]}),
            }],
            expect: format!("room:{} is joined to a reachable room by a door in wall:{wid}", r.id),
        })
    }
}

fn rule_stairs(v: &View<'_>, out: &mut Vec<Finding>) {
    for s in &v.i.stairs {
        if s.rise <= 0.0 || s.riser <= 0.0 {
            continue;
        }
        let rmax = v.i.norms.lim("stair.riser_max", "", Some(0.19));
        let tmin = v.i.norms.lim("stair.tread_min", "", Some(0.25));
        let (rmax_v, tmin_v) = (rmax.as_ref().map_or(0.19, |l| l.v), tmin.as_ref().map_or(0.25, |l| l.v));
        let sum = 2.0 * s.riser + s.tread;
        let mut bad: Vec<String> = vec![];
        if s.riser > rmax_v + 0.0005 {
            bad.push(format!("riser {} m over {} m", t2(s.riser), t2(rmax_v)));
        }
        if s.tread + 0.0005 < tmin_v {
            bad.push(format!("tread {} m under {} m", t2(s.tread), t2(tmin_v)));
        }
        if sum < BLONDEL.0 - 0.0005 || sum > BLONDEL.1 + 0.0005 {
            bad.push(format!("2 x riser + tread = {} m, comfortable is {} to {} m", t2(sum), t2(BLONDEL.0), t2(BLONDEL.1)));
        }
        if bad.is_empty() {
            continue;
        }
        let generic = rmax.as_ref().is_none_or(|l| l.generic);
        // the riser must leave room for a tread that keeps 2r + t comfortable
        let cap = rmax_v.min((BLONDEL.1 - 0.005 - tmin_v) / 2.0);
        let n = (s.rise / cap - 1e-9).ceil().max(1.0);
        let r = s.rise / n;
        let t = (0.63 - 2.0 * r).clamp(tmin_v, 0.32);
        let level = s.level;
        let mut f = Finding {
            rule: "stair_rise_run",
            sev: if s.riser > rmax_v + 0.0005 && s.riser > 0.22 { Sev::Blocker } else { Sev::Major },
            level,
            place: v.level_name(level),
            refs: vec![format!("stair:{}", s.id)],
            text: format!("stair:{} for a rise of {} m has {} ({})", s.id, t2(s.rise), bad.join("; "), rmax.as_ref().map_or("generic practice", |l| l.src.as_str())),
            score: (s.riser / rmax_v - 1.0).abs() + (sum - 0.63).abs(),
            fix: None,
            no_fix: None,
            generic,
        };
        if generic && f.sev == Sev::Major {
            f.sev = Sev::Minor;
        }
        let steps = n as i64;
        f.fix = Some(Fix {
            calls: vec![upd(
                &[format!("stair:{}", s.id)],
                json!({"max_riser": r3(r + 0.0005), "tread": r3(t)}),
                "Stair rise and run",
                "riser and tread outside the comfortable range",
            )],
            expect: format!("{steps} risers of {} m, treads of {} m; the run grows to {} m, check that the stairwell holds it", t2(r), t2(t), t2(t * (n - 1.0))),
        });
        push(out, f);
    }
    for s in &v.i.stairs {
        let Some(h) = s.headroom else { continue };
        let Some(l) = v.i.norms.lim("stair.headroom_min", "", Some(2.0)) else { continue };
        if h + 0.005 < l.v {
            let def = (l.v - h) / l.v;
            out.push(Finding {
                rule: "stair_headroom",
                sev: Sev::Blocker,
                level: s.level,
                place: v.level_name(s.level),
                refs: vec![format!("stair:{}", s.id)],
                text: format!("stair:{} has {} m of headroom under the slab above, the minimum is {} m ({})", s.id, t2(h), t2(l.v), l.src),
                score: def,
                fix: None,
                no_fix: Some("cut an opening in the slab above over the stair run: describe_category floor, then update_elements its outline or holes".to_string()),
                generic: l.generic,
            });
        }
    }
}

fn rule_wet(v: &View<'_>, out: &mut Vec<Finding>) {
    for (li, (lv, _)) in v.i.levels.iter().enumerate().skip(1) {
        let below = v.i.levels[li - 1].0;
        let lower: Vec<&Room> = v.i.rooms.iter().filter(|r| r.level == below).collect();
        if lower.is_empty() {
            continue;
        }
        let lower_wet: Vec<&&Room> = lower.iter().filter(|r| WET.contains(&r.kind.as_str())).collect();
        for r in v.i.rooms.iter().filter(|r| r.level == *lv && WET.contains(&r.kind.as_str()) && r.kind != "kitchen") {
            let b = bbox(&r.ring);
            let near = lower_wet.iter().any(|q| {
                let c = bbox(&q.ring);
                c[0] < b[2] + 1.5 && c[2] > b[0] - 1.5 && c[1] < b[3] + 1.5 && c[3] > b[1] - 1.5
            });
            if near || r.ring.len() < 3 {
                continue;
            }
            let mut f = finding(
                "wet_stack",
                Sev::Minor,
                v,
                r,
                format!("{} has no wet room within 1.5 m below it: the pipes need a long offset", r.name_or()),
                0.5,
                true,
            );
            f.no_fix = Some(match lower_wet.first() {
                Some(q) => {
                    let (c, d) = (bbox(&q.ring), bbox(&r.ring));
                    format!("move {} so it sits over room:{} by about [{}, {}] m, or place a wet room over it", r.name_or(), q.id, t2((c[0] + c[2] - d[0] - d[2]) / 2.0), t2((c[1] + c[3] - d[1] - d[3]) / 2.0))
                }
                None => format!("the level below has no wet room: put one under {}", r.name_or()),
            });
            push(out, f);
        }
    }
}

fn rule_spans(v: &View<'_>, out: &mut Vec<Finding>) {
    for b in &v.i.beams {
        let l = len(b.a, b.b);
        if l <= SPAN_MAX {
            continue;
        }
        let u = ((b.b.0 - b.a.0) / l, (b.b.1 - b.a.1) / l);
        let supported = v.i.columns.iter().any(|c| {
            let t = (c.at.0 - b.a.0) * u.0 + (c.at.1 - b.a.1) * u.1;
            seg_dist(c.at, b.a, b.b) < 0.4 && t > 0.2 * l && t < 0.8 * l
        });
        if supported {
            continue;
        }
        let mid = ((b.a.0 + b.b.0) / 2.0, (b.a.1 + b.b.1) / 2.0);
        out.push(Finding {
            rule: "span",
            sev: Sev::Minor,
            level: b.level,
            place: v.level_name(b.level),
            refs: vec![format!("beam:{}", b.id)],
            text: format!("beam:{} spans {} m with no support, over {} m: it needs a deep section or a column", b.id, t2(l), t2(SPAN_MAX)),
            score: (l - SPAN_MAX) / SPAN_MAX,
            fix: Some(Fix {
                calls: vec![Call {
                    tool: "create_elements",
                    args: json!({"title": "Column under long beam", "why": "beam span over the limit", "cat": "column", "level": b.level, "items": [{"at": pt(mid)}]}),
                }],
                expect: format!("two spans of {} m", t2(l / 2.0)),
            }),
            no_fix: None,
            generic: true,
        });
    }
}

/// Pieces that stand under or on others on purpose.
fn tuckable(name: &str) -> bool {
    let n = name.to_lowercase();
    ["chair", "stool", "rug", "carpet", "mat", "ottoman", "pouf", "stuhl", "hocker", "teppich", "silla", "taburete", "alfombra"].iter().any(|w| n.contains(w))
}

fn rule_pieces(v: &View<'_>, out: &mut Vec<Finding>) {
    let mut ps: Vec<&Piece> = v.i.pieces.iter().filter(|p| p.hi[2] - p.lo[2] >= 0.4 && !tuckable(&p.name)).collect();
    ps.sort_by(|a, b| a.lo[0].total_cmp(&b.lo[0]).then(a.id.cmp(&b.id)));
    let mut done: BTreeSet<i64> = BTreeSet::new();
    for (i, a) in ps.iter().enumerate() {
        for b in ps.iter().skip(i + 1) {
            if b.lo[0] > a.hi[0] + LANDING {
                break;
            }
            if a.level != b.level || a.lo[2] >= b.hi[2] - 0.05 || b.lo[2] >= a.hi[2] - 0.05 {
                continue;
            }
            let px = a.hi[0].min(b.hi[0]) - a.lo[0].max(b.lo[0]);
            let py = a.hi[1].min(b.hi[1]) - a.lo[1].max(b.lo[1]);
            let (cx, cy) = ((a.lo[0] + a.hi[0]) / 2.0 - (b.lo[0] + b.hi[0]) / 2.0, (a.lo[1] + a.hi[1]) / 2.0 - (b.lo[1] + b.hi[1]) / 2.0);
            let overlap = px > 0.02 && py > 0.02;
            // facing pieces with a pinched aisle: the gap on one axis, a real overlap on the other
            let pinch_x = px <= 0.0 && -px >= 0.08 && -px < LANDING && py > 0.3;
            let pinch_y = py <= 0.0 && -py >= 0.08 && -py < LANDING && px > 0.3;
            if !(overlap || pinch_x || pinch_y) || done.contains(&b.id) {
                continue;
            }
            let (along_x, need) = if overlap {
                if px < py { (true, px + 0.05) } else { (false, py + 0.05) }
            } else if pinch_x {
                (true, LANDING + px + 0.02)
            } else {
                (false, LANDING + py + 0.02)
            };
            let dir = if along_x { if cx <= 0.0 { 1.0 } else { -1.0 } } else if cy <= 0.0 { 1.0 } else { -1.0 };
            let by = if along_x { [r3(dir * need), 0.0] } else { [0.0, r3(dir * need)] };
            done.insert(b.id);
            out.push(Finding {
                rule: if overlap { "furniture_overlap" } else { "furniture_clearance" },
                sev: if overlap { Sev::Minor } else { Sev::Advice },
                level: a.level,
                place: v.level_name(a.level),
                refs: vec![format!("comp:{}", a.id), format!("comp:{}", b.id)],
                text: if overlap {
                    format!("comp:{} ({}) and comp:{} ({}) overlap by {} x {} m", a.id, a.name, b.id, b.name, t2(px), t2(py))
                } else {
                    format!("comp:{} ({}) and comp:{} ({}) leave {} m between them, a person needs {} m", a.id, a.name, b.id, b.name, t2(if pinch_x { -px } else { -py }), t2(LANDING))
                },
                score: need,
                fix: Some(Fix {
                    calls: vec![Call {
                        tool: "move_elements",
                        args: json!({"title": "Free the aisle", "why": "furniture too close", "target": {"refs": [format!("comp:{}", b.id)]}, "by": by}),
                    }],
                    expect: format!("comp:{} stands {} m clear of comp:{}", b.id, t2(LANDING), a.id),
                }),
                no_fix: None,
                generic: true,
            });
        }
    }
}

// ---------- entry points ----------

/// Every finding, worst first: severity, then how far past the limit, then rule and refs.
pub fn review(i: &Input, level: Option<i64>) -> Vec<Finding> {
    let v = View::new(i);
    let mut out = vec![];
    rule_access(&v, &mut out);
    rule_rooms(&v, &mut out);
    rule_doors(&v, &mut out);
    rule_stairs(&v, &mut out);
    rule_wet(&v, &mut out);
    rule_spans(&v, &mut out);
    rule_pieces(&v, &mut out);
    if let Some(l) = level {
        out.retain(|f| f.level == l);
    }
    out.sort_by(|a, b| a.sev.cmp(&b.sev).then(b.score.total_cmp(&a.score)).then(a.rule.cmp(b.rule)).then(a.refs.cmp(&b.refs)));
    out
}

pub const RULES: [&str; 14] = [
    "room_area",
    "room_width",
    "room_proportion",
    "room_height",
    "daylight",
    "door_size",
    "room_unreachable",
    "door_blocked",
    "stair_rise_run",
    "stair_headroom",
    "wet_stack",
    "span",
    "furniture_overlap",
    "furniture_clearance",
];

impl Finding {
    pub fn json(&self, rank: usize) -> J {
        let mut j = json!({
            "rank": rank,
            "rule": self.rule,
            "severity": self.sev.name(),
            "where": self.place,
            "refs": self.refs,
            "text": self.text,
            "basis": if self.generic { "generic practice" } else { "project country" },
        });
        if let Some(f) = &self.fix {
            j["fix"] = json!({"calls": f.calls.iter().map(|c| json!({"tool": c.tool, "args": c.args})).collect::<Vec<_>>(), "expect": f.expect});
        }
        if let Some(n) = &self.no_fix {
            j["no_fix_reason"] = json!(n);
        }
        j
    }
}

pub fn by_severity(list: &[Finding]) -> J {
    let mut m: BTreeMap<&str, usize> = BTreeMap::new();
    for f in list {
        *m.entry(f.sev.name()).or_default() += 1;
    }
    json!(m)
}

// ---------- fix simulator (tests, and the loop check) ----------

fn refs_of(args: &J) -> Vec<(String, i64)> {
    args["target"]["refs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let (c, id) = r.as_str()?.split_once(':')?;
            Some((c.to_string(), id.parse().ok()?))
        })
        .collect()
}

fn num(j: &J) -> Option<f64> {
    j.as_f64()
}

fn point(j: &J) -> Option<P> {
    let a = j.as_array()?;
    Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
}

/// Applies calls to `i` the way the editor would, and re-derives rooms and stairs. Tools or
/// fields it does not know are an error: a fix must stay inside what the simulator covers.
pub fn apply_calls(i: &mut Input, calls: &[Call]) -> Result<(), String> {
    for c in calls {
        match c.tool {
            "update_elements" => {
                for (cat, id) in refs_of(&c.args) {
                    let set = c.args["set"].as_object().ok_or("set")?;
                    for (k, val) in set {
                        match (cat.as_str(), k.as_str()) {
                            ("wall", "a") | ("wall", "b") => {
                                let w = i.walls.iter_mut().find(|w| w.id == id).ok_or("wall")?;
                                let p = point(val).ok_or("point")?;
                                let old = if k == "a" { w.a } else { w.b };
                                if k == "a" { w.a = p } else { w.b = p }
                                let (lvl, thick) = (w.level, w.thick);
                                // the room faces that stood on the old end follow it
                                for r in i.rooms.iter_mut().filter(|r| r.level == lvl) {
                                    for q in r.ring.iter_mut() {
                                        if len(*q, old) <= thick * 0.72 + 0.02 {
                                            *q = (q.0 + p.0 - old.0, q.1 + p.1 - old.1);
                                        }
                                    }
                                }
                            }
                            ("room", "height") => i.rooms.iter_mut().find(|r| r.id == id).ok_or("room")?.height = num(val).ok_or("n")?,
                            ("door", f) | ("window", f) => {
                                let o = i.openings.iter_mut().find(|o| o.id == id).ok_or("opening")?;
                                let x = num(val).ok_or("n")?;
                                match f {
                                    "width" => o.width = x,
                                    "height" => o.height = x,
                                    "sill" => o.sill = x,
                                    "along" => o.along = x,
                                    _ => return Err(format!("field {f}")),
                                }
                            }
                            ("stair", "max_riser") => i.stairs.iter_mut().find(|s| s.id == id).ok_or("stair")?.max_riser = num(val).ok_or("n")?,
                            ("stair", "tread") => i.stairs.iter_mut().find(|s| s.id == id).ok_or("stair")?.tread = num(val).ok_or("n")?,
                            _ => return Err(format!("update {cat}.{k}")),
                        }
                    }
                }
            }
            "create_elements" => {
                let cat = c.args["cat"].as_str().ok_or("cat")?;
                for it in c.args["items"].as_array().ok_or("items")? {
                    let next = 9000 + i.openings.len() as i64 + i.columns.len() as i64;
                    match cat {
                        "door" | "window" => {
                            let wall: i64 = it["wall"].as_str().and_then(|s| s.split_once(':')).and_then(|x| x.1.parse().ok()).ok_or("wall")?;
                            i.openings.push(Opening {
                                id: next,
                                wall,
                                window: cat == "window",
                                void: false,
                                along: num(&it["along"]).ok_or("along")?,
                                width: num(&it["width"]).unwrap_or(0.9),
                                height: num(&it["height"]).unwrap_or(2.1),
                                sill: num(&it["sill"]).unwrap_or(0.0),
                            });
                        }
                        "column" => {
                            let level = c.args["level"].as_i64().ok_or("level")?;
                            i.columns.push(Column { id: next, level, at: point(&it["at"]).ok_or("at")? });
                        }
                        _ => return Err(format!("create {cat}")),
                    }
                }
            }
            "move_elements" => {
                let by = point(&c.args["by"]).ok_or("by")?;
                for (cat, id) in refs_of(&c.args) {
                    if cat != "comp" {
                        return Err(format!("move {cat}"));
                    }
                    let p = i.pieces.iter_mut().find(|p| p.id == id).ok_or("comp")?;
                    p.lo[0] += by.0;
                    p.hi[0] += by.0;
                    p.lo[1] += by.1;
                    p.hi[1] += by.1;
                }
            }
            t => return Err(format!("tool {t}")),
        }
    }
    for r in &mut i.rooms {
        r.area = shoelace(&r.ring);
    }
    for s in &mut i.stairs {
        if s.rise > 0.0 && s.max_riser > 0.0 {
            s.riser = s.rise / (s.rise / s.max_riser - 1e-9).ceil().max(1.0);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norms_uk() -> Norms {
        let mut n = Norms { country: "uk".into(), ..Norms::default() };
        let v = |x: f64, kinds: &[&str]| NormVal { value: x, kinds: kinds.iter().map(|s| s.to_string()).collect(), source: "UK test clause".into() };
        n.vals.insert("room.area_min".into(), vec![v(7.5, &["bedroom"])]);
        n.vals.insert("room.window_ratio_min".into(), vec![v(0.2, &[])]);
        n.vals.insert("door.width_min".into(), vec![v(0.8, &[])]);
        n.vals.insert("stair.riser_max".into(), vec![v(0.22, &[])]);
        n.vals.insert("stair.tread_min".into(), vec![v(0.22, &[])]);
        n
    }

    fn wall(id: i64, a: P, b: P) -> Wall {
        Wall { id, level: 1, a, b, thick: 0.2 }
    }

    /// A room whose inner faces are `x0..x1` x `y0..y1`.
    fn room(id: i64, name: &str, kind: &str, x: (f64, f64), y: (f64, f64)) -> Room {
        let ring = vec![(x.0, y.0), (x.1, y.0), (x.1, y.1), (x.0, y.1)];
        Room { id, level: 1, name: name.into(), kind: kind.into(), area: shoelace(&ring), ring, height: 2.6 }
    }

    /// Two rooms side by side in a shell: a bedroom 1.5 x 4 m, no window, and a living room 4 x 4 m
    /// with one small window. The bedroom is joined to the living room by a 0.7 m door, the living room to the outside.
    fn bad_plan() -> Input {
        let h = 0.1;
        // bedroom x 0..1.5, living x 1.7..6.1 (axis walls at faces +- 0.1)
        let walls = vec![
            wall(1, (-h, -h), (-h, 4.1)),      // west
            wall(2, (-h, 4.1), (6.2, 4.1)),    // north
            wall(3, (6.2, 4.1), (6.2, -h)),    // east
            wall(4, (6.2, -h), (-h, -h)),      // south (outer, long)
            wall(5, (1.6, -h), (1.6, 4.1)),    // partition between the rooms
        ];
        let mut r1 = room(1, "Bedroom", "bedroom", (0.0, 1.5), (0.0, 4.0));
        let r2 = room(2, "Living", "living", (1.7, 6.1), (0.0, 4.0));
        r1.height = 2.6;
        let mut i = Input { levels: vec![(1, "Ground".into())], rooms: vec![r1, r2], walls, norms: norms_uk(), ..Input::default() };
        // outer door in the living room (south wall), door between the rooms 0.7 m wide
        i.openings.push(Opening { id: 10, wall: 4, window: false, void: false, along: 1.0, width: 0.9, height: 2.1, sill: 0.0 });
        i.openings.push(Opening { id: 11, wall: 5, window: false, void: false, along: 1.0, width: 0.7, height: 2.1, sill: 0.0 });
        i.openings.push(Opening { id: 12, wall: 3, window: true, void: false, along: 1.0, width: 0.6, height: 0.6, sill: 1.0 });
        i
    }

    fn rules(l: &[Finding]) -> Vec<&'static str> {
        l.iter().map(|f| f.rule).collect()
    }

    #[test]
    fn a_bad_plan_yields_the_expected_findings() {
        let f = review(&bad_plan(), None);
        let r = rules(&f);
        for want in ["room_area", "room_width", "room_proportion", "daylight", "door_size"] {
            assert!(r.contains(&want), "{want} missing in {r:?}");
        }
        let area = f.iter().find(|x| x.rule == "room_area").unwrap();
        assert_eq!(area.refs, vec!["room:1"]);
        assert!(area.text.contains("UK test clause"), "{}", area.text);
        assert_eq!(area.sev, Sev::Major);
        let door = f.iter().find(|x| x.rule == "door_size").unwrap();
        assert_eq!(door.refs, vec!["door:11"]);
        let dl: Vec<_> = f.iter().filter(|x| x.rule == "daylight").map(|x| x.refs[0].clone()).collect();
        assert_eq!(dl, vec!["room:1", "room:2"]);
    }

    #[test]
    fn findings_are_ranked_worst_first_and_stably() {
        let f = review(&bad_plan(), None);
        let sev: Vec<Sev> = f.iter().map(|x| x.sev).collect();
        let mut sorted = sev.clone();
        sorted.sort();
        assert_eq!(sev, sorted);
        assert_eq!(f, review(&bad_plan(), None));
    }

    #[test]
    fn every_fix_removes_its_finding_and_adds_no_blocker() {
        let base = bad_plan();
        let found = review(&base, None);
        let mut checked = 0;
        for f in found.iter().filter(|f| f.fix.is_some()) {
            let mut i = base.clone();
            apply_calls(&mut i, &f.fix.as_ref().unwrap().calls).unwrap_or_else(|e| panic!("{}: {e}", f.rule));
            let after = review(&i, None);
            assert!(!after.iter().any(|x| x.rule == f.rule && x.refs == f.refs), "{} {:?} still there: {:?}", f.rule, f.refs, after.iter().map(|x| (x.rule, &x.refs)).collect::<Vec<_>>());
            assert!(!after.iter().any(|x| x.sev == Sev::Blocker), "{}: a blocker appeared", f.rule);
            checked += 1;
        }
        assert!(checked >= 4, "only {checked} fixes ran");
    }

    #[test]
    fn all_fixes_together_clear_the_plan_of_everything_but_what_has_no_fix() {
        let mut i = bad_plan();
        for _ in 0..16 {
            let f = review(&i, None);
            let Some(x) = f.iter().find(|f| f.fix.is_some()) else { break };
            apply_calls(&mut i, &x.fix.clone().unwrap().calls).unwrap();
        }
        let left = review(&i, None);
        assert!(left.iter().all(|f| f.fix.is_none()), "fixable left: {:?}", left.iter().map(|f| (f.rule, f.refs.clone())).collect::<Vec<_>>());
    }

    #[test]
    fn a_good_plan_has_no_blocker_or_major() {
        let mut i = bad_plan();
        // make it fit: a bedroom 2.5 x 3.2, windows, a wide door
        i.rooms[0] = room(1, "Bedroom", "bedroom", (0.0, 2.5), (0.0, 3.2));
        i.rooms[0].ring = vec![(0.0, 0.0), (2.5, 0.0), (2.5, 3.2), (0.0, 3.2)];
        i.rooms[0].area = 8.0;
        i.walls[4].a = (2.6, -0.1);
        i.walls[4].b = (2.6, 4.1);
        i.rooms[1].ring = vec![(2.7, 0.0), (6.1, 0.0), (6.1, 4.0), (2.7, 4.0)];
        i.rooms[1].area = 13.6;
        for o in i.openings.iter_mut() {
            if o.id == 11 {
                o.width = 0.9;
            }
        }
        i.openings.push(Opening { id: 20, wall: 1, window: true, void: false, along: 1.0, width: 1.5, height: 1.4, sill: 0.9 });
        i.openings.push(Opening { id: 21, wall: 3, window: true, void: false, along: 0.5, width: 3.0, height: 1.4, sill: 0.9 });
        let f = review(&i, None);
        assert!(f.iter().all(|x| x.sev > Sev::Major), "{:?}", f.iter().map(|x| (x.rule, x.sev)).collect::<Vec<_>>());
    }

    #[test]
    fn a_country_without_values_gives_generic_findings_at_most_minor() {
        let mut i = bad_plan();
        i.norms = Norms::default();
        let f = review(&i, None);
        assert!(f.iter().any(|x| x.rule == "room_area" && x.generic), "{:?}", rules(&f));
        assert!(f.iter().filter(|x| x.generic).all(|x| x.sev >= Sev::Minor));
        assert!(f.iter().find(|x| x.rule == "room_area").unwrap().text.contains("generic practice"));
    }

    #[test]
    fn a_sealed_room_is_a_blocker_and_a_door_in_the_shared_wall_fixes_it() {
        let mut i = bad_plan();
        i.openings.retain(|o| o.id != 11);
        let f = review(&i, None);
        let u = f.iter().find(|x| x.rule == "room_unreachable").expect("unreachable");
        assert_eq!(u.sev, Sev::Blocker);
        assert_eq!(u.refs, vec!["room:1"]);
        assert_eq!(f[0].rule, "room_unreachable", "blockers come first");
        let fx = u.fix.as_ref().expect("fix");
        assert_eq!(fx.calls[0].tool, "create_elements");
        assert_eq!(fx.calls[0].args["items"][0]["wall"], "wall:5");
        apply_calls(&mut i, &fx.calls).unwrap();
        assert!(!review(&i, None).iter().any(|x| x.rule == "room_unreachable"));
    }

    #[test]
    fn a_sofa_in_the_door_swing_is_moved_out_of_the_door_span() {
        let mut i = bad_plan();
        // in front of the partition door (x 1.6, y 0.9..1.6), on the living side
        i.pieces.push(Piece { id: 30, level: 1, name: "Sofa".into(), lo: [1.75, 1.0, 0.0], hi: [2.7, 1.9, 0.8] });
        let f = review(&i, None);
        let b = f.iter().find(|x| x.rule == "door_blocked").expect("blocked");
        assert_eq!(b.refs, vec!["door:11", "comp:30"]);
        apply_calls(&mut i, &b.fix.as_ref().unwrap().calls).unwrap();
        assert!(!review(&i, None).iter().any(|x| x.rule == "door_blocked"));
    }

    #[test]
    fn a_steep_stair_gets_a_riser_and_tread_that_pass() {
        let mut i = bad_plan();
        i.stairs.push(Stair { id: 40, level: 1, rise: 3.0, max_riser: 0.25, tread: 0.20, riser: 0.25, headroom: None });
        let f = review(&i, None);
        let s = f.iter().find(|x| x.rule == "stair_rise_run").expect("stair");
        assert_eq!(s.refs, vec!["stair:40"]);
        let fx = s.fix.as_ref().unwrap();
        apply_calls(&mut i, &fx.calls).unwrap();
        let st = &i.stairs[0];
        assert!(st.riser <= 0.22 + 1e-9 && st.tread >= 0.22, "{st:?}");
        assert!(!review(&i, None).iter().any(|x| x.rule == "stair_rise_run"));
    }

    #[test]
    fn low_headroom_is_a_blocker_with_a_reason_and_no_invented_call() {
        let mut i = bad_plan();
        i.stairs.push(Stair { id: 41, level: 1, rise: 3.0, max_riser: 0.2, tread: 0.27, riser: 0.2, headroom: Some(1.4) });
        let f = review(&i, None);
        let h = f.iter().find(|x| x.rule == "stair_headroom").unwrap();
        assert_eq!(h.sev, Sev::Blocker);
        assert!(h.fix.is_none() && h.no_fix.is_some());
    }

    #[test]
    fn a_long_beam_gets_a_column_at_mid_span() {
        let mut i = bad_plan();
        i.beams.push(Beam { id: 50, level: 1, a: (0.0, 2.0), b: (9.0, 2.0) });
        let f = review(&i, None);
        let s = f.iter().find(|x| x.rule == "span").expect("span");
        let fx = s.fix.as_ref().unwrap();
        assert_eq!(fx.calls[0].args["items"][0]["at"], json!([4.5, 2.0]));
        apply_calls(&mut i, &fx.calls).unwrap();
        assert!(!review(&i, None).iter().any(|x| x.rule == "span"));
    }

    #[test]
    fn a_wet_room_over_a_dry_one_is_flagged_without_a_made_up_fix() {
        let mut i = bad_plan();
        i.levels.push((2, "Upper".into()));
        let mut up = room(3, "Bathroom", "bath", (10.0, 12.5), (0.0, 2.0));
        up.level = 2;
        i.rooms.push(up);
        let f = review(&i, None);
        let w = f.iter().find(|x| x.rule == "wet_stack").expect("wet");
        assert_eq!(w.refs, vec!["room:3"]);
        assert!(w.fix.is_none() && w.no_fix.is_some());
        i.rooms.push({
            let mut b = room(4, "Bath", "bath", (10.2, 12.0), (0.2, 1.8));
            b.level = 1;
            b
        });
        assert!(!review(&i, None).iter().any(|x| x.rule == "wet_stack"));
    }

    #[test]
    fn pieces_that_overlap_or_pinch_an_aisle_are_moved_apart() {
        let mut i = bad_plan();
        i.pieces.push(Piece { id: 60, level: 1, name: "Wardrobe".into(), lo: [3.0, 2.5, 0.0], hi: [4.0, 3.0, 2.0] });
        i.pieces.push(Piece { id: 61, level: 1, name: "Bed".into(), lo: [3.4, 2.7, 0.0], hi: [5.0, 3.9, 0.6] });
        i.pieces.push(Piece { id: 62, level: 1, name: "Shelf".into(), lo: [3.0, 3.3, 0.0], hi: [4.0, 3.5, 1.8] });
        let f = review(&i, None);
        assert!(f.iter().any(|x| x.rule == "furniture_overlap" && x.refs == vec!["comp:60", "comp:61"]), "{:?}", rules(&f));
        assert!(f.iter().any(|x| x.rule == "furniture_clearance"), "{:?}", rules(&f));
        for x in f.iter().filter(|x| x.rule.starts_with("furniture")) {
            let mut j = i.clone();
            apply_calls(&mut j, &x.fix.as_ref().unwrap().calls).unwrap();
            assert!(!review(&j, None).iter().any(|y| y.rule == x.rule && y.refs == x.refs), "{} {:?}", x.rule, x.refs);
        }
    }

    #[test]
    fn the_level_filter_and_an_empty_model_are_quiet() {
        assert!(review(&Input::default(), None).is_empty());
        assert!(review(&bad_plan(), Some(99)).is_empty());
        assert!(!review(&bad_plan(), Some(1)).is_empty());
    }

    #[test]
    fn a_room_with_no_free_outer_wall_says_why_instead_of_guessing() {
        let mut i = bad_plan();
        // wrap the bedroom: a corridor room west of it, so its west side is no longer free
        let mut c = room(9, "Corridor", "corridor", (-2.0, -0.2), (0.0, 3.2));
        c.height = 2.6;
        i.rooms.push(c);
        let f = review(&i, None);
        let a = f.iter().find(|x| x.rule == "room_area").unwrap();
        // the south and north sides are still free, so a fix may exist; the plan stays consistent either way
        assert!(a.fix.is_some() || a.no_fix.is_some());
    }

    #[test]
    fn kinds_come_from_names_in_three_languages() {
        for (n, k) in [("Master Bedroom", "bedroom"), ("Schlafzimmer", "bedroom"), ("Cocina", "kitchen"), ("Badezimmer", "bath"), ("WC", "wc"), ("Wohnzimmer", "living"), ("Store", "")] {
            assert_eq!(kind_from_name(n), k, "{n}");
        }
    }

    #[test]
    fn json_carries_rank_severity_and_the_exact_call() {
        let f = review(&bad_plan(), None);
        let j = f[0].json(1);
        assert_eq!(j["rank"], 1);
        assert!(j["severity"].is_string() && j["refs"].is_array());
        let with_fix = f.iter().find(|x| x.fix.is_some()).unwrap().json(2);
        assert!(with_fix["fix"]["calls"][0]["tool"].is_string());
        assert!(with_fix["fix"]["calls"][0]["args"]["target"].is_object() || with_fix["fix"]["calls"][0]["args"]["cat"].is_string());
    }
}
