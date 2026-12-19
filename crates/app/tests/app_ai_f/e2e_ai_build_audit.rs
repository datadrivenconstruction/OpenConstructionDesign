// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Typical building requests as a model writes them (`demo_buildings.json`: an office, a house
//! with a garage, a warehouse, a school, a floor added on top...), applied, then the model is
//! looked at as a person would: walls meet, slabs carry them, the roof is on top, stairs join
//! the storeys, openings open to somewhere, nothing is doubled, and the replies say what is open.

use crate::e2e_ai_common::*;
use ddc_app::editor::Editor;
use serde_json::Value as J;
use std::collections::BTreeMap;

const SCENES: &str = include_str!("../../src/ai/ui/demo_buildings.json");

type P = (f64, f64);

/// Every turn of the scene sent and applied when it planned anything; the replies of all calls.
pub fn build(name: &str) -> (Editor, Vec<(String, bool)>) {
    let all: J = serde_json::from_str(SCENES).unwrap();
    let turns = all[name]["turns"].as_array().unwrap_or_else(|| panic!("no scene {name}")).clone();
    let mut ed = Editor::new_in_memory().unwrap();
    let mut replies = vec![];
    for t in &turns {
        let calls = t.as_array().unwrap().iter().map(|c| tool(c[0].as_str().unwrap(), c[1].clone())).collect();
        let (mut s, p) = run(&mut ed, calls);
        replies.extend(tool_results(&p));
        if s.plan().is_some_and(|p| !p.items.is_empty()) {
            apply_and_check(&mut s, &mut ed);
        }
    }
    (ed, replies)
}

fn nums(ed: &Editor, sql: &str) -> Vec<Vec<f64>> {
    let mut st = ed.model.sql().prepare(sql).unwrap();
    let n = st.column_count();
    let rows = st
        .query_map([], |r| (0..n).map(|i| r.get::<_, Option<f64>>(i).map(|v| v.unwrap_or(f64::NAN))).collect::<Result<Vec<f64>, _>>())
        .unwrap();
    let out: Vec<Vec<f64>> = rows.map(Result::unwrap).collect();
    out
}

fn ring(ed: &Editor, sql: &str, id: f64) -> Vec<P> {
    let mut st = ed.model.sql().prepare(sql).unwrap();
    let rows = st.query_map([id as i64], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?))).unwrap();
    let out: Vec<P> = rows.map(Result::unwrap).collect();
    out
}

fn seg_dist(q: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 < 1e-12 { 0.0 } else { (((q.0 - a.0) * dx + (q.1 - a.1) * dy) / l2).clamp(0.0, 1.0) };
    (a.0 + t * dx - q.0).hypot(a.1 + t * dy - q.1)
}

/// Inside the outline or within `tol` of its edge.
fn covers(poly: &[P], q: P, tol: f64) -> bool {
    let n = poly.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if seg_dist(q, a, b) < tol {
            return true;
        }
        if (a.1 > q.1) != (b.1 > q.1) && q.0 < a.0 + (q.1 - a.1) * (b.0 - a.0) / (b.1 - a.1) {
            inside = !inside;
        }
    }
    inside
}

/// Whether the ray from `p` along `d` crosses the segment `a`-`b`.
fn ray_hits(p: P, d: P, a: P, b: P) -> bool {
    let e = (b.0 - a.0, b.1 - a.1);
    let den = d.0 * e.1 - d.1 * e.0;
    if den.abs() < 1e-12 {
        return false;
    }
    let ap = (a.0 - p.0, a.1 - p.1);
    let (t, u) = ((ap.0 * e.1 - ap.1 * e.0) / den, (ap.0 * d.1 - ap.1 * d.0) / den);
    t > 1e-6 && (-1e-9..=1.0 + 1e-9).contains(&u)
}

struct Flat {
    lv: i64,
    z: f64,
    ring: Vec<P>,
}

struct Wall {
    id: i64,
    lv: i64,
    a: P,
    b: P,
    base: f64,
    top: f64,
}

impl Wall {
    fn mid(&self) -> P {
        ((self.a.0 + self.b.0) / 2.0, (self.a.1 + self.b.1) / 2.0)
    }
    /// The two sides of the middle: a point `d` off the axis and the direction away from it.
    fn sides(&self, d: f64) -> [(P, P); 2] {
        let l = (self.b.0 - self.a.0).hypot(self.b.1 - self.a.1).max(1e-9);
        let n = (-(self.b.1 - self.a.1) / l, (self.b.0 - self.a.0) / l);
        let m = self.mid();
        [((m.0 + n.0 * d, m.1 + n.1 * d), n), ((m.0 - n.0 * d, m.1 - n.1 * d), (-n.0, -n.1))]
    }
}

/// Defects by kind: how many, and the first few.
#[derive(Default)]
pub struct Found(BTreeMap<&'static str, (usize, Vec<String>)>);

impl Found {
    fn add(&mut self, kind: &'static str, what: String) {
        let e = self.0.entry(kind).or_default();
        e.0 += 1;
        if e.1.len() < 3 {
            e.1.push(what);
        }
    }
    pub fn count(&self, kind: &str) -> usize {
        self.0.get(kind).map_or(0, |e| e.0)
    }
    pub fn total(&self) -> usize {
        self.0.values().map(|e| e.0).sum()
    }
    pub fn text(&self) -> String {
        self.0.iter().map(|(k, (n, ex))| format!("  {k} x{n}: {}", ex.join(" | "))).collect::<Vec<_>>().join("\n")
    }
}

/// The applied model as a person checks it, and the replies of the calls that built it.
pub fn audit(ed: &Editor, replies: &[(String, bool)]) -> Found {
    let mut f = Found::default();
    let mut notes = String::new();
    for (text, err) in replies {
        if *err {
            f.add("refused", text.chars().take(240).collect());
            continue;
        }
        if text.contains("\"achieved\"") {
            f.add("not_achieved", text.chars().take(240).collect());
        }
        if let Ok(v) = serde_json::from_str::<J>(text) {
            for k in ["lacks", "warnings"] {
                notes.push_str(&v[k].to_string().to_lowercase());
            }
        }
    }
    let levels: Vec<(i64, f64)> = nums(ed, "SELECT id, elevation FROM level ORDER BY elevation").iter().map(|r| (r[0] as i64, r[1])).collect();
    let z_of = |lv: i64| levels.iter().find(|l| l.0 == lv).map_or(0.0, |l| l.1);
    for w in levels.windows(2) {
        if (w[1].1 - w[0].1).abs() < 0.05 {
            f.add("level_dup", format!("levels {} and {} at {}", w[0].0, w[1].0, w[0].1));
        }
    }
    for (id, z) in &levels {
        let q = format!(
            "SELECT (SELECT count(*) FROM wall WHERE level={id}) + (SELECT count(*) FROM slab WHERE level={id}) + \
             (SELECT count(*) FROM room WHERE level={id}) + (SELECT count(*) FROM col WHERE level={id}) + \
             (SELECT count(*) FROM beam WHERE level={id}) + (SELECT count(*) FROM roof WHERE level={id}) + \
             (SELECT count(*) FROM stair WHERE level={id} OR top_level={id}) + (SELECT count(*) FROM col WHERE top_level={id})"
        );
        if nums(ed, &q)[0][0] == 0.0 {
            f.add("level_empty", format!("level {id} at {z}"));
        }
    }
    let walls: Vec<Wall> = nums(ed, "SELECT w.id, w.level, ax, ay, bx, by, l.elevation + w.base_offset, l.elevation + w.base_offset + w.height FROM wall w JOIN level l ON l.id=w.level")
        .iter()
        .map(|r| Wall { id: r[0] as i64, lv: r[1] as i64, a: (r[2], r[3]), b: (r[4], r[5]), base: r[6], top: r[7] })
        .collect();
    let flats = |table: &str, vsql: &str| -> Vec<Flat> {
        nums(ed, &format!("SELECT s.id, s.level, l.elevation + s.offset FROM {table} s JOIN level l ON l.id=s.level"))
            .iter()
            .map(|r| Flat { lv: r[1] as i64, z: r[2], ring: ring(ed, vsql, r[0]) })
            .collect()
    };
    let slabs = flats("slab", "SELECT x, y FROM slab_vertex WHERE slab=?1 AND ring=0 ORDER BY idx");
    let roofs = flats("roof", "SELECT x, y FROM roof_vertex WHERE roof=?1 ORDER BY idx");
    let cols = nums(ed, "SELECT c.id, c.x, c.y, l.elevation + c.base_offset, COALESCE(t.elevation, l.elevation) + c.top_offset FROM col c JOIN level l ON l.id=c.level LEFT JOIN level t ON t.id=c.top_level");
    let on_slab = |lv: i64, q: P, tol: f64| slabs.iter().any(|s| s.lv == lv && (s.z - z_of(lv)).abs() < 0.5 && covers(&s.ring, q, tol));
    // walls: ends that meet another wall, no wall doubled, a slab under each
    for w in &walls {
        for end in [w.a, w.b] {
            let met = walls.iter().any(|o| o.id != w.id && o.lv == w.lv && seg_dist(end, o.a, o.b) < 0.05);
            if !met {
                f.add("wall_free_end", format!("wall {} at ({:.2}, {:.2})", w.id, end.0, end.1));
            }
        }
        let l = (w.b.0 - w.a.0).hypot(w.b.1 - w.a.1).max(1e-9);
        let u = ((w.b.0 - w.a.0) / l, (w.b.1 - w.a.1) / l);
        let t = |p: P| (p.0 - w.a.0) * u.0 + (p.1 - w.a.1) * u.1;
        let off = |p: P| ((p.0 - w.a.0) * u.1 - (p.1 - w.a.1) * u.0).abs();
        for o in walls.iter().filter(|o| o.id > w.id && o.lv == w.lv && off(o.a) < 0.02 && off(o.b) < 0.02) {
            let (o0, o1) = (t(o.a).min(t(o.b)), t(o.a).max(t(o.b)));
            if o1.min(l) - o0.max(0.0) > 0.05 {
                f.add("wall_dup", format!("walls {} and {}", w.id, o.id));
            }
        }
        if !on_slab(w.lv, w.mid(), 0.05) {
            f.add("wall_no_slab", format!("wall {} (level {})", w.id, w.lv));
        }
    }
    // openings but sleeves of pipes (void): a side is outdoors when no wall of the level stands that way; a window with no
    // outdoor side is inside the building, a door above the ground to an outdoor side with no
    // floor there (a balcony) opens into the air
    let lowest = walls.iter().map(|w| z_of(w.lv)).fold(f64::INFINITY, f64::min);
    for (wall, door) in nums(ed, "SELECT wall, lower(kind) LIKE '%door%' FROM opening WHERE kind <> 'void'").iter().map(|r| (r[0] as i64, r[1] > 0.5)) {
        let Some(w) = walls.iter().find(|w| w.id == wall) else { continue };
        let out: Vec<P> = w
            .sides(0.3)
            .into_iter()
            .filter(|(p, d)| !walls.iter().any(|o| o.id != w.id && o.lv == w.lv && ray_hits(*p, *d, o.a, o.b)))
            .map(|(p, _)| p)
            .collect();
        if !door && out.is_empty() {
            f.add("window_inside", format!("window in wall {}", w.id));
        }
        if door && z_of(w.lv) > lowest + 0.5 && out.iter().any(|p| !on_slab(w.lv, *p, 0.0)) {
            f.add("door_to_air", format!("door in wall {} on level {}", w.id, w.lv));
        }
    }
    // walls a roof squeezed below a usable height (a lower roof read as over an upper storey)
    for w in &walls {
        let low = ed.model.wall_top_profile(w.id).unwrap().is_some_and(|t| t.iter().any(|p| p.1 < 1.0));
        if low && w.top - z_of(w.lv) > 1.0 {
            f.add("wall_cut_low", format!("wall {} (level {})", w.id, w.lv));
        }
    }
    // roofs: on the walls and columns under them, never under a wall top; every top wall covered.
    // A wall on a roof's edge standing on about its height (an upper storey beside an annex roof)
    // is not under it.
    for (i, r) in roofs.iter().enumerate() {
        let edge = |q: P| (0..r.ring.len()).any(|k| seg_dist(q, r.ring[k], r.ring[(k + 1) % r.ring.len()]) < 0.05);
        let under: Vec<f64> = walls
            .iter()
            .filter(|w| covers(&r.ring, w.mid(), 0.05) && !(edge(w.mid()) && w.base > r.z - 1.0))
            .map(|w| w.top)
            .chain(cols.iter().filter(|c| covers(&r.ring, (c[1], c[2]), 0.05)).map(|c| c[4]))
            .collect();
        let top = under.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if under.is_empty() {
            f.add("roof_unsupported", format!("roof {i} at {:.2}", r.z));
        } else if r.z < top - 0.05 {
            f.add("roof_low", format!("roof {i} at {:.2} under tops up to {top:.2}", r.z));
        } else if r.z > top + 1.0 {
            f.add("roof_floats", format!("roof {i} at {:.2} over tops at {top:.2}", r.z));
        }
    }
    for w in &walls {
        let roofed = roofs.iter().any(|r| r.z >= w.top - 0.05 && covers(&r.ring, w.mid(), 0.05));
        let floored = slabs.iter().any(|s| s.lv != w.lv && s.z >= w.top - 0.3 && covers(&s.ring, w.mid(), 0.05));
        if !roofed && !floored {
            f.add("open_top", format!("wall {} tops at {:.2}", w.id, w.top));
        }
    }
    // storeys: a stair from each storey of rooms to the next, its well in the floor above
    let storeys: Vec<f64> = nums(ed, "SELECT DISTINCT l.elevation FROM room r JOIN level l ON l.id=r.level ORDER BY l.elevation").iter().map(|r| r[0]).collect();
    let stairs = nums(ed, "SELECT a.elevation, t.elevation FROM stair s JOIN level a ON a.id=s.level JOIN level t ON t.id=s.top_level");
    for w in storeys.windows(2) {
        if !stairs.iter().any(|s| s[0] <= w[0] + 0.05 && s[1] >= w[1] - 0.05) {
            f.add("storey_no_stair", format!("{} to {}", w[0], w[1]));
        }
    }
    let wells = nums(ed, "SELECT (SELECT count(*) FROM shaft) + (SELECT count(DISTINCT slab||'/'||ring) FROM slab_vertex WHERE ring>0)")[0][0] as usize;
    if wells < stairs.len() {
        f.add("stair_no_well", format!("{} stairs, {wells} wells", stairs.len()));
    }
    // rooms closed by walls, none twice
    let rooms = nums(ed, "SELECT id, level, px, py FROM room");
    for (k, r) in rooms.iter().enumerate() {
        if ed.model.room_quantities(r[0] as i64).unwrap().is_none() {
            f.add("room_open", format!("room {}", r[0]));
        }
        if rooms[..k].iter().any(|o| o[1] == r[1] && (o[2] - r[2]).hypot(o[3] - r[3]) < 0.1) {
            f.add("room_dup", format!("room {}", r[0]));
        }
    }
    // frame: columns not doubled, beam ends on a column, beams under the floor they carry
    for (k, c) in cols.iter().enumerate() {
        if cols[..k].iter().any(|o| (o[1] - c[1]).hypot(o[2] - c[2]) < 0.05 && o[3] < c[4] - 0.05 && c[3] < o[4] - 0.05) {
            f.add("col_dup", format!("column {}", c[0]));
        }
    }
    for b in nums(ed, "SELECT b.id, ax, ay, l.elevation + az, bx, by, l.elevation + bz FROM beam b JOIN level l ON l.id=b.level") {
        for (x, y, z) in [(b[1], b[2], b[3]), (b[4], b[5], b[6])] {
            let held = cols.iter().any(|c| (c[1] - x).hypot(c[2] - y) < 0.3 && c[3] - 0.05 <= z && z <= c[4] + 0.5);
            if !held {
                f.add("beam_free_end", format!("beam {} at ({x:.1}, {y:.1}, {z:.2})", b[0]));
            }
        }
        let mid = ((b[1] + b[4]) / 2.0, (b[2] + b[5]) / 2.0);
        let z = (b[3] + b[6]) / 2.0;
        if slabs.iter().any(|s| covers(&s.ring, mid, 0.05) && z > s.z - 0.15 && z < s.z + 0.5) {
            f.add("beam_through_floor", format!("beam {} centre at {z:.2}", b[0]));
        }
    }
    // the replies name what is still open
    for (kind, word) in [
        ("storey_no_stair", "stair"),
        ("wall_no_slab", "slab"),
        ("room_open", "room"),
        ("roof_low", "roof"),
        ("roof_unsupported", "roof"),
        ("open_top", "roof"),
        ("door_to_air", "door"),
        ("window_inside", "window"),
    ] {
        if f.count(kind) > 0 && !notes.contains(word) {
            f.add("reply_silent", kind.to_string());
        }
    }
    f
}

fn audited(name: &str) -> Found {
    let (ed, replies) = build(name);
    audit(&ed, &replies)
}

/// The scene audited: every defect found is one of `open`, the defects the scene's own plan
/// leaves for the model to fix after reading the reply (each is named there).
fn clean(name: &str, open: &[&str]) {
    let f = audited(name);
    let new: Vec<&&str> = f.0.keys().filter(|k| !open.contains(k)).collect();
    assert!(new.is_empty(), "{name}: {new:?}\n{}", f.text());
}

#[test]
fn audit_office5() {
    clean("office5", &[]);
}

#[test]
fn audit_house_garage() {
    clean("house_garage", &[]);
}

#[test]
fn audit_warehouse() {
    clean("warehouse", &[]);
}

#[test]
fn audit_shed() {
    clean("shed", &[]);
}

#[test]
fn audit_school() {
    clean("school", &[]);
}

#[test]
fn audit_add_floor() {
    clean("add_floor", &[]);
}

/// The copied ground floor brings its entrance door up and meets the roof the first call put on
/// the empty top storey: the copy's reply names both, the model fixes them in its next step.
#[test]
fn audit_flats_copy() {
    clean("flats_copy", &["door_to_air", "roof_low", "open_top"]);
}

#[test]
fn audit_bungalow() {
    clean("bungalow", &[]);
}

#[test]
fn audit_steel_office() {
    clean("steel_office", &[]);
}

#[test]
fn audit_family_house() {
    clean("family_house", &[]);
}

/// A floor added on top: the roof it rises through goes, the new roof takes its place, and the
/// reply says which roof went.
#[test]
fn a_storey_added_on_top_replaces_the_roof_it_rises_through() {
    let (ed, replies) = build("add_floor");
    let (text, err) = &replies[1];
    assert!(!err && text.contains("\"replaced\"") && text.contains("roof:"), "{text}");
    let roofs = nums(&ed, "SELECT l.elevation + r.offset FROM roof r JOIN level l ON l.id=r.level");
    assert_eq!(roofs.len(), 1, "{roofs:?}");
    assert!(roofs[0][0] > 21.6 - 1e-6, "the roof is on the new storey: {roofs:?}");
}

/// A storey copied up: the reply names the entrance door it carried into the air and the roof
/// standing inside the copied walls.
#[test]
fn a_storey_copied_up_names_the_door_and_the_roof_it_left_wrong() {
    let (_ed, replies) = build("flats_copy");
    let (text, err) = &replies[1];
    assert!(!err, "{text}");
    let v: J = serde_json::from_str(text).unwrap();
    let lacks = v["lacks"].to_string();
    assert_eq!(lacks.matches("door:").count(), 3, "the entrance on each of the three copies: {lacks}");
    assert!(lacks.contains("roof:") && lacks.contains("inside the copied walls"), "{lacks}");
}
