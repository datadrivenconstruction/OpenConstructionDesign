// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a built family is, in numbers its author can judge: the size of each part in each type,
//! the side of the host it stands on, parts that float, cross or never show, cuts that cut
//! nothing, parameters that change nothing and types that break. Each finding names the likely
//! cause. Pure and bounded by counts, not by a clock; under a token (`crate::cancel`) that stops
//! it, what was measured by then stays and the rest is named. The cheap and telling comes first.

use super::ext::{split_target, Nest, NestOf};
use super::{Category, Family, Hosting, Kind, Lod, Param, Resolved, Value};
use super::build::Built;
use crate::cancel;
use crate::math::V3;
use crate::mesh::Mesh;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

/// Parts nearer than this touch, m: doors and drawers stand in their frames with such a play.
pub const TOUCH: f64 = 0.003 + 1e-6;
/// Types measured; further ones are counted.
pub const TYPES_READ: usize = 6;
/// Findings listed.
pub const LISTED: usize = 12;
/// Bodies past which contact is not checked.
const BODIES_MAX: usize = 600;
/// Triangle pairs all contact tests of one family may take.
const CONTACT_WORK: u64 = 30_000_000;
/// Triangle pairs all overlap volumes of one family may take.
const OVERLAP_WORK: u64 = 1_500_000;
/// Triangles all parameter trials of one family may build.
const TRIAL_WORK: usize = 6_000_000;
/// Types whose parts are checked against each other; further ones are named.
const TYPES_CHECKED: usize = 16;
/// States checked so: types, switches flipped, nested parts exchanged.
const STATES_CHECKED: usize = 32;
/// Triangles the types kept for that may hold together.
const HELD: usize = 3_000_000;

type Bx = [[f64; 3]; 2];

#[derive(Clone, Debug, PartialEq)]
pub struct PartFact {
    pub name: String,
    pub copies: usize,
    /// Box size of one copy along x, y, z, m: the least and the most over the copies.
    pub one: [f64; 3],
    pub most: [f64; 3],
    /// Box of all its copies, m.
    pub bx: Bx,
    pub volume: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeFact {
    pub name: String,
    pub bx: Bx,
    pub volume: f64,
    pub parts: Vec<PartFact>,
    /// Why it does not build.
    pub broken: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub types: Vec<TypeFact>,
    pub types_more: usize,
    /// Where it stands on its host.
    pub side: String,
    /// Findings with the likely cause, the worst first.
    pub check: Vec<String>,
    pub check_more: usize,
    /// What a stop left unmeasured.
    pub skipped: Vec<String>,
}

/// One step of the checks: all of it, or nothing and a word that it is missing.
fn step(what: &str, check: &mut Vec<String>, skipped: &mut Vec<String>, run: impl FnOnce(&mut Vec<String>)) {
    let mut found = vec![];
    if !cancel::requested() {
        run(&mut found);
    }
    if cancel::requested() {
        skipped.push(what.into());
    } else {
        check.extend(found);
    }
}

fn join(a: &Bx, b: &Bx) -> Bx {
    let mut o = *a;
    for k in 0..3 {
        o[0][k] = o[0][k].min(b[0][k]);
        o[1][k] = o[1][k].max(b[1][k]);
    }
    o
}

/// Largest gap between two boxes along an axis; below 0 they overlap.
fn gap(a: &Bx, b: &Bx) -> f64 {
    (0..3).map(|k| (a[0][k] - b[1][k]).max(b[0][k] - a[1][k])).fold(f64::MIN, f64::max)
}

fn within(a: &Bx, b: &Bx) -> bool {
    (0..3).all(|k| a[0][k] >= b[0][k] - 1e-6 && a[1][k] <= b[1][k] + 1e-6)
}

fn mm(v: f64) -> String {
    let v = v * 1000.0;
    if (v - v.round()).abs() < 0.05 { format!("{}", v.round() + 0.0) } else { format!("{v:.1}") }
}

/// One drawn body: its part and its own mesh.
struct Body {
    part: usize,
    mesh: Mesh,
    bx: Bx,
}

fn bodies(b: &Built) -> Vec<Body> {
    let mut by: BTreeMap<u32, (Mesh, BTreeMap<u32, u32>)> = BTreeMap::new();
    for (t, f) in b.mesh.triangles.iter().zip(&b.mesh.face_of) {
        let (m, ids) = by.entry(*f).or_default();
        let t2 = t.map(|i| {
            *ids.entry(i).or_insert_with(|| {
                m.positions.push(b.mesh.positions[i as usize]);
                m.positions.len() as u32 - 1
            })
        });
        m.triangles.push(t2);
        m.face_of.push(0);
    }
    by.into_iter()
        .map(|(part, (mesh, _))| {
            let bx = box_of(&mesh.positions);
            Body { part: part as usize, mesh, bx }
        })
        .collect()
}

fn box_of(p: &[V3]) -> Bx {
    let mut b = [[f64::MAX; 3], [f64::MIN; 3]];
    for v in p {
        for (k, x) in [v.x, v.y, v.z].into_iter().enumerate() {
            b[0][k] = b[0][k].min(x);
            b[1][k] = b[1][k].max(x);
        }
    }
    b
}

/// The triangles of `m` that reach into `bx` grown by `by`.
fn near(m: &Mesh, bx: &Bx, by: f64) -> Mesh {
    let triangles: Vec<[u32; 3]> = m
        .triangles
        .iter()
        .filter(|t| {
            let p = t.map(|i| m.positions[i as usize]);
            let c = box_of(&p);
            (0..3).all(|k| c[0][k] <= bx[1][k] + by && c[1][k] >= bx[0][k] - by)
        })
        .copied()
        .collect();
    Mesh { positions: m.positions.clone(), face_of: vec![0; triangles.len()], triangles }
}

/// The two bodies meet or one lies in the other; `None` when the work is spent.
fn meet(a: &Body, b: &Body, work: &mut u64) -> Option<bool> {
    if gap(&a.bx, &b.bx) > TOUCH {
        return Some(false);
    }
    let (na, nb) = (near(&a.mesh, &b.bx, TOUCH), near(&b.mesh, &a.bx, TOUCH));
    let pairs = na.triangles.len() as u64 * nb.triangles.len() as u64;
    if *work < pairs {
        return None;
    }
    *work -= pairs;
    if crate::mesh_dist::mesh_distance(&na, &nb).is_some_and(|c| c.dist <= TOUCH) {
        return Some(true);
    }
    let (small, big) = if within(&a.bx, &b.bx) { (a, b) } else { (b, a) };
    Some(within(&small.bx, &big.bx) && in_solid(small.mesh.positions[0], &big.mesh))
}

/// A point inside a closed mesh, by the solid angle.
fn in_solid(p: V3, m: &Mesh) -> bool {
    let mut w = 0.0;
    for t in &m.triangles {
        let [a, b, c] = t.map(|i| m.positions[i as usize] - p);
        let (la, lb, lc) = (a.len(), b.len(), c.len());
        let d = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
        w += 2.0 * a.dot(b.cross(c)).atan2(d);
    }
    (w / (4.0 * std::f64::consts::PI)).abs() > 0.5
}

/// The category a plain word of a name stands for; only words with one reading.
fn named_kind(w: &str) -> Option<(&str, &'static str)> {
    let cat = match w {
        "door" => "door",
        "window" => "window",
        "chair" | "sofa" | "bed" | "desk" | "table" => "furniture",
        "sink" | "toilet" | "washbasin" | "bathtub" => "plumbing",
        "lamp" | "luminaire" => "lighting",
        "tree" | "shrub" => "planting",
        "car" | "truck" => "vehicle",
        _ => return None,
    };
    Some((w, cat))
}

/// Where the body stands against its host, and what is wrong with that.
fn side(f: &Family, r: &Resolved, bx: &Bx) -> (String, Option<String>) {
    let (y0, y1, z0, z1) = (bx[0][1], bx[1][1], bx[0][2], bx[1][2]);
    match f.hosting {
        Hosting::Wall => {
            let door = matches!(f.category, Category::Door | Category::Window);
            if door && f.solids.iter().any(|s| f.opens_wall(s) && !r.hidden.contains(&s.name)) {
                // the model sets a window on its sill
                let sill = f.param("Sill").and(r.num("Sill")).filter(|s| *s > TOUCH && z0 > s / 2.0);
                if let Some(s) = sill {
                    return (
                        format!("in an opening of the wall: z = 0 is the lower edge of the opening, the body runs z {} to {} mm", mm(z0), mm(z1)),
                        Some(format!("the body starts {} mm above its opening: the parameter Sill ({} mm) lifts the opening and the product together; draw from z = 0 to Height and leave Sill out of every z", mm(z0), mm(s))),
                    );
                }
                return (format!("in an opening of the wall: the wall axis is y = 0, the body runs y {} to {} mm", mm(y0), mm(y1)), None);
            }
            let s = format!("on the wall: its face is y = 0, the room is y > 0, the body runs y {} to {} mm, z {} to {} mm from the foot of the wall", mm(y0), mm(y1), mm(z0), mm(z1));
            let bad = if y1 <= TOUCH {
                Some(format!("the body lies behind the wall: y runs {} to {} mm, but y must be >= 0 (wall face y = 0, room y > 0); mirror the y values", mm(y0), mm(y1)))
            } else if -y0 > y1 && !f.solids.iter().any(|s| f.cuts_host(s)) {
                Some(format!("most of the body is inside the wall (y {} to {} mm): the wall face is y = 0 and the body belongs at y >= 0", mm(y0), mm(y1)))
            } else if y0 > TOUCH {
                Some(format!("the body hangs {} mm off the wall: nothing reaches the wall face y = 0", mm(y0)))
            } else {
                None
            };
            (s, bad)
        }
        Hosting::Ceiling => {
            let s = format!("under the ceiling: its soffit is z = 0, the room is z < 0, the body runs z {} to {} mm", mm(z0), mm(z1));
            let bad = if z0 >= -TOUCH {
                Some(format!("the body lies above the ceiling: z runs {} to {} mm, but z must be <= 0 (soffit z = 0, the body hangs down)", mm(z0), mm(z1)))
            } else if z1 < -TOUCH {
                Some(format!("the body hangs {} mm under the ceiling: nothing reaches the soffit z = 0", mm(-z1)))
            } else {
                None
            };
            (s, bad)
        }
        h => {
            let s = format!("stands free or on a {}: the floor is z = 0, the body runs z {} to {} mm", if h == Hosting::Face { "face" } else { "floor" }, mm(z0), mm(z1));
            let stands = h == Hosting::Floor
                || matches!(f.category, Category::Furniture | Category::Casework | Category::Planting | Category::Entourage | Category::Vehicle);
            let bad = if !stands {
                None
            } else if z1 <= TOUCH {
                Some(format!("the body lies under the floor: z runs {} to {} mm, but z must be >= 0 (floor z = 0)", mm(z0), mm(z1)))
            } else if z0 > 0.005 {
                Some(format!("the body hangs {} mm above the floor: nothing reaches z = 0; move it down or use host wall or ceiling", mm(z0)))
            } else {
                None
            };
            (s, bad)
        }
    }
}

/// The body rests on its host by itself.
fn rests(f: &Family, bx: &Bx) -> bool {
    match f.hosting {
        Hosting::Wall => bx[0][1] <= TOUCH && bx[1][1] >= -TOUCH,
        Hosting::Ceiling => bx[1][2] >= -TOUCH,
        _ => bx[0][2] <= TOUCH,
    }
}

/// `false`: the work ran out, and boxes that touch were taken for parts that touch.
fn floating(f: &Family, b: &Built, bs: &[Body], work: &mut u64, out: &mut Vec<String>) -> bool {
    if bs.len() > BODIES_MAX {
        out.push(format!("{} bodies: contact between them was not checked (limit {BODIES_MAX})", bs.len()));
        return true;
    }
    let mut group: Vec<usize> = (0..bs.len()).collect();
    fn root(g: &mut [usize], mut i: usize) -> usize {
        while g[i] != i {
            g[i] = g[g[i]];
            i = g[i];
        }
        i
    }
    let mut order: Vec<(f64, usize, usize)> = vec![];
    for i in 0..bs.len() {
        for j in i + 1..bs.len() {
            let g = gap(&bs[i].bx, &bs[j].bx);
            if g <= TOUCH {
                order.push((g, i, j));
            }
        }
    }
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut whole = true;
    for (_, i, j) in order {
        let (a, b) = (root(&mut group, i), root(&mut group, j));
        if a == b {
            continue;
        }
        let met = meet(&bs[i], &bs[j], work);
        whole &= met.is_some();
        // past the budget touching boxes count as touching
        if met != Some(false) {
            group[a] = b;
        }
    }
    let mut sets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..bs.len() {
        sets.entry(root(&mut group, i)).or_default().push(i);
    }
    let vol = |v: &Vec<usize>| v.iter().map(|i| b.parts[bs[*i].part].volume).sum::<f64>();
    let Some(main) = sets.iter().max_by(|a, b| vol(a.1).total_cmp(&vol(b.1))).map(|s| *s.0) else { return whole };
    // one line per part, with how many of its copies float and the nearest body
    let mut lost: BTreeMap<&str, (usize, f64, String)> = BTreeMap::new();
    for (k, v) in &sets {
        if *k == main || v.iter().any(|i| rests(f, &bs[*i].bx)) {
            continue;
        }
        let near = bs
            .iter()
            .enumerate()
            .filter(|(i, _)| !v.contains(i))
            .map(|(i, o)| (v.iter().map(|j| gap(&bs[*j].bx, &o.bx)).fold(f64::MAX, f64::min), i))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((g, n)) = near else { continue };
        for i in v {
            let e = lost.entry(&b.parts[bs[*i].part].name).or_insert((0, g, b.parts[bs[n].part].name.clone()));
            e.0 += 1;
        }
    }
    for (name, (n, g, by)) in lost {
        let all = bs.iter().filter(|x| b.parts[x.part].name == name).count();
        let of = if all > 1 { format!(" ({n} of {all} copies)") } else { String::new() };
        let how = if g > 0.0 { format!("the nearest part {by} is {} mm away", mm(g)) } else { format!("it only comes near {by}") };
        out.push(format!("part {name}{of} floats: it touches no other part; {how}. Check its at/z/dir, or extend it until it meets the part that carries it"));
    }
    whole
}

/// `false`: the work ran out before every pair was measured.
fn crossing(f: &Family, b: &Built, bs: &[Body], work: &mut u64, out: &mut Vec<String>) -> bool {
    let size = |i: usize| b.parts[bs[i].part].volume;
    let mut whole = true;
    let mut seen: Vec<(&str, &str)> = vec![];
    let mut found: Vec<(f64, String)> = vec![];
    for i in 0..bs.len().min(BODIES_MAX) {
        for j in i + 1..bs.len().min(BODIES_MAX) {
            let (na, nb) = (b.parts[bs[i].part].name.as_str(), b.parts[bs[j].part].name.as_str());
            if seen.contains(&(na, nb)) {
                continue;
            }
            let common: f64 = (0..3)
                .map(|k| (bs[i].bx[1][k].min(bs[j].bx[1][k]) - bs[i].bx[0][k].max(bs[j].bx[0][k])).max(0.0))
                .product();
            let (s, l) = if size(i) <= size(j) { (i, j) } else { (j, i) };
            if common < 0.5 * size(s) || size(s) <= 0.0 {
                continue;
            }
            let pairs = bs[i].mesh.triangles.len() as u64 * bs[j].mesh.triangles.len() as u64;
            if pairs > *work {
                whole = false;
                continue;
            }
            *work -= pairs;
            seen.push((na, nb));
            let share = crate::gsolid_vol::intersect_volume(&bs[l].mesh, &bs[s].mesh).abs() / size(s);
            let (sn, ln) = (&b.parts[bs[s].part].name, &b.parts[bs[l].part].name);
            let meant = f.solids.iter().any(|x| &x.name == sn && x.inside.as_deref() == Some(ln.as_str()));
            if meant {
                continue;
            }
            if share > 0.99 {
                found.push((share, format!("part {sn} lies wholly inside {ln}: it cannot be seen unless {ln} is glass; hollow {ln} out, move {sn} to its surface, or say inside: {ln} when it belongs there")));
            } else if share > 0.5 {
                found.push((share, format!("part {sn} crosses {ln}: {:.0} % of it is inside", share * 100.0)));
            }
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.extend(found.into_iter().map(|x| x.1));
    whole
}

/// What a build shows: equal prints mean that nothing anyone can see or count has changed.
fn print(f: &Family, r: &Resolved, lod: Lod) -> Result<(u64, usize), String> {
    let b = f.build_check(r, lod).map_err(|e| e.to_string())?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let n = |x: f64, h: &mut std::collections::hash_map::DefaultHasher| ((x * 1e7).round() as i64).hash(h);
    let pts = |m: &Mesh, h: &mut std::collections::hash_map::DefaultHasher| {
        m.positions.iter().for_each(|p| [p.x, p.y, p.z].into_iter().for_each(|x| n(x, h)));
    };
    pts(&b.mesh, &mut h);
    for p in &b.parts {
        (&p.name, &p.material, p.color, p.visible, p.void).hash(&mut h);
        n(p.volume * 1e3, &mut h);
    }
    for (p, q) in &b.plan {
        [p.x, p.y, q.x, q.y].into_iter().for_each(|x| n(x, &mut h));
    }
    for m in f.void_meshes(r, lod).map_err(|e| e.to_string())? {
        pts(&m, &mut h);
    }
    for p in f.ports(r).map_err(|e| e.to_string())? {
        [p.at.x, p.at.y, p.at.z, p.dir.x, p.dir.y, p.dir.z, p.size, p.height.unwrap_or(0.0)].into_iter().for_each(|x| n(x, &mut h));
    }
    Ok((h.finish(), b.mesh.triangles.len()))
}

/// Another value of the parameter inside its limits, near the present one.
fn other(f: &Family, name: &str, kind: Kind, v: &Value) -> Option<Value> {
    let Value::Num(v) = v else { return Some(Value::Text("other".into())) };
    let v = *v;
    if kind == Kind::Bool {
        return Some(Value::Num(if v > 0.5 { 0.0 } else { 1.0 }));
    }
    let step = match kind {
        Kind::Int => 1.0,
        Kind::Angle => 0.12,
        _ if v.abs() < 1e-9 => 0.05,
        _ => v.abs() * 0.07,
    };
    [v + step, v - step].into_iter().find(|x| f.check_limit(name, *x).is_ok() && (v <= 0.0 || *x > 0.0)).map(Value::Num)
}

/// A number of a parameter as people write it.
fn said(kind: Kind, x: f64) -> String {
    match kind {
        Kind::Length => format!("{} mm", mm(x)),
        Kind::Angle => format!("{:.1} deg", x.to_degrees()),
        _ => format!("{}", (x * 1e6).round() / 1e6),
    }
}

fn idle_params(f: &Family, types: &[(String, Vec<(String, Value)>)], work: &mut usize, out: &mut Vec<String>) {
    let (mut idle, mut unread, mut breaks) = (vec![], vec![], vec![]);
    let mut bases: BTreeMap<(usize, usize), Option<(u64, usize)>> = BTreeMap::new();
    for p in f.params.iter().filter(|p| p.formula.is_none()) {
        let mut acts = p.kind == Kind::FamilyType || p.name == super::HOST_THICKNESS;
        for (ti, (tn, vals)) in types.iter().enumerate() {
            if acts {
                break;
            }
            let now = vals.iter().find(|v| v.0 == p.name).map_or(&p.default, |v| &v.1);
            let Some(new) = other(f, &p.name, p.kind, now) else { continue };
            let split = |with: Option<&Value>| {
                let mut v = vals.clone();
                let mut iv = vec![];
                if let Some(x) = with {
                    v.retain(|e| e.0 != p.name);
                    (if p.instance { &mut iv } else { &mut v }).push((p.name.clone(), x.clone()));
                }
                f.resolve(&v, &iv).map_err(|e| e.to_string())
            };
            let Ok(base) = split(None) else { continue };
            for (li, lod) in [Lod::Medium, Lod::Fine, Lod::Coarse].into_iter().enumerate() {
                if *work == 0 || cancel::requested() {
                    break;
                }
                let Some((a, n)) = *bases.entry((ti, li)).or_insert_with(|| print(f, &base, lod).ok()) else { break };
                *work = work.saturating_sub(n);
                match split(Some(&new)).and_then(|r| print(f, &r, lod)) {
                    Ok((b, _)) if a == b => {}
                    Ok(_) => acts = true,
                    Err(e) => {
                        acts = true;
                        let x = match &new {
                            Value::Num(x) => said(p.kind, *x),
                            Value::Text(t) => t.clone(),
                        };
                        breaks.push(format!("parameter {} breaks the family near its value: {x} in type {tn}: {e}. Give it min and max, or make the parts follow it", p.name));
                    }
                }
                if acts {
                    break;
                }
            }
        }
        // the opening in the wall reads these by name
        let opens = matches!(f.category, Category::Door | Category::Window) && ["Width", "Height", "Sill"].contains(&p.name.as_str());
        if !acts && *work > 0 && !opens {
            (if p.kind == Kind::Text { &mut unread } else { &mut idle }).push(p.name.clone());
        }
    }
    out.extend(breaks);
    if !idle.is_empty() {
        out.push(format!("these parameters change nothing in any type: {}. Use each in a part or formula, or leave it out", idle.join(", ")));
    }
    if !unread.is_empty() {
        out.push(format!("these texts are stored as data only, nothing draws them: {}", unread.join(", ")));
    }
}

/// What the checks of all states of one family may still spend, and what they found.
struct Look {
    contact: u64,
    overlap: u64,
    /// Print of the bodies of each state checked, and its name.
    seen: Vec<(u64, String)>,
    /// What is found where, the text of the first state it shows in, and the names of all.
    found: Vec<(String, String, Vec<String>)>,
    /// States checked in part or not at all.
    left: Vec<String>,
}

/// Print of what the checks of a state read.
fn shape_of(f: &Family, r: &Resolved, b: &Built) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let voids = f.void_meshes(r, Lod::Coarse).unwrap_or_default();
    for m in std::iter::once(&b.mesh).chain(&voids) {
        (m.positions.len(), &m.triangles).hash(&mut h);
        m.positions.iter().for_each(|p| [p.x, p.y, p.z].into_iter().for_each(|x| ((x * 1e7).round() as i64).hash(&mut h)));
    }
    b.parts.iter().for_each(|p| (&p.name, p.visible, p.void).hash(&mut h));
    r.hidden.hash(&mut h);
    h.finish()
}

/// What a finding is about, without the numbers that change from state to state.
fn gist(text: &str) -> String {
    let head = text.split(": ").next().unwrap_or(text).trim_start_matches(|c: char| c.is_ascii_digit());
    match (head.find(" ("), head.rfind(')')) {
        (Some(a), Some(b)) if a < b => format!("{}{}", &head[..a], &head[b + 1..]),
        _ => head.to_string(),
    }
}

/// The first `n` names and how many more there are.
fn names(v: &[String], n: usize) -> String {
    let more = if v.len() > n { format!(" and {} more", v.len() - n) } else { String::new() };
    format!("{}{more}", v[..v.len().min(n)].join(", "))
}

impl Look {
    fn state(&mut self, f: &Family, name: &str, r: &Resolved, b: &Built) {
        let print = shape_of(f, r, b);
        if cancel::requested() {
            self.left.push(name.into());
            return;
        }
        if let Some((_, same)) = self.seen.iter().find(|s| s.0 == print) {
            self.found.iter_mut().filter(|x| x.2.contains(same)).for_each(|x| x.2.push(name.into()));
            if self.left.contains(same) {
                self.left.push(name.into());
            }
            self.seen.push((print, name.into()));
            return;
        }
        let bs = bodies(b);
        let (mut got, mut stopped, mut whole) = (vec![], vec![], true);
        step("", &mut got, &mut stopped, |c| whole &= floating(f, b, &bs, &mut self.contact, c));
        step("", &mut got, &mut stopped, |c| empty_cuts(f, r, &bs, c));
        step("", &mut got, &mut stopped, |c| whole &= crossing(f, b, &bs, &mut self.overlap, c));
        if !whole || !stopped.is_empty() {
            self.left.push(name.into());
        }
        for text in got {
            let about = gist(&text);
            match self.found.iter_mut().find(|x| x.0 == about) {
                Some(x) if x.2.last().is_some_and(|l| l == name) => {}
                Some(x) => x.2.push(name.into()),
                None => self.found.push((about, text, vec![name.into()])),
            }
        }
        self.seen.push((print, name.into()));
    }

    /// The findings, each once with the states it holds in; a family of one state names none.
    fn tell(&self) -> impl Iterator<Item = String> + '_ {
        let (n, one) = (self.seen.len(), self.seen.len() == 1 && self.left.is_empty());
        self.found.iter().map(move |(_, text, at)| match at.len() {
            _ if one => text.clone(),
            k if k == n && n > 1 => format!("in every state checked: {text}"),
            _ => format!("{}: {text}", names(at, 3)),
        })
    }
}

/// A state a person can set besides the types.
struct Setting {
    name: String,
    param: String,
    vals: Vec<(String, Value)>,
    inst: Vec<(String, Value)>,
}

/// From the values `vals`: each switch flipped, each nested part exchanged, one at a time.
fn settings(f: &Family, of: &str, vals: &[(String, Value)]) -> Vec<Setting> {
    let mut out = vec![];
    for p in f.params.iter().filter(|p| p.formula.is_none() && !f.ext.has_text_formula(&p.name)) {
        let now = vals.iter().find(|v| v.0 == p.name).map_or(&p.default, |v| &v.1);
        let to: Vec<(String, Value)> = match (p.kind, now) {
            (Kind::Bool, Value::Num(v)) => {
                let (word, x) = if *v > 0.5 { ("off", 0.0) } else { ("on", 1.0) };
                vec![(format!("{} {word}", p.name), Value::Num(x))]
            }
            (Kind::FamilyType, Value::Text(t)) => alternatives(f, p)
                .into_iter()
                .filter(|a| split_target(a) != split_target(t))
                .map(|a| (format!("{} = {a}", p.name), Value::Text(a)))
                .collect(),
            _ => continue,
        };
        for (what, x) in to {
            let (mut vals, mut inst) = (vals.to_vec(), vec![]);
            vals.retain(|v| v.0 != p.name);
            (if p.instance { &mut inst } else { &mut vals }).push((p.name.clone(), x));
            out.push(Setting { name: format!("{of}with {what}"), param: p.name.clone(), vals, inst });
        }
    }
    out
}

/// What a nested type parameter can be set to: every type of the families it names, and of those
/// that nothing else places and that take the values its nests give.
fn alternatives(f: &Family, p: &Param) -> Vec<String> {
    let named = |q: &Param| -> Vec<String> {
        let set = f.types.iter().flat_map(|t| &t.values).filter(|v| v.0 == q.name).map(|v| &v.1);
        std::iter::once(&q.default)
            .chain(set)
            .filter_map(|v| match v {
                Value::Text(t) => Some(split_target(t).0),
                Value::Num(_) => None,
            })
            .collect()
    };
    let here: Vec<&Nest> = f.ext.nests.iter().filter(|n| matches!(&n.of, NestOf::Param(x) if *x == p.name)).collect();
    if here.is_empty() {
        return vec![];
    }
    let mine = named(p);
    let others: Vec<&Param> = f.params.iter().filter(|q| q.kind == Kind::FamilyType && q.name != p.name).collect();
    let taken = |c: &Family| {
        f.ext.nests.iter().any(|n| matches!(&n.of, NestOf::Family { family, .. } if *family == c.name))
            // a formula may choose any of them
            || others.iter().any(|q| f.ext.has_text_formula(&q.name) || named(q).contains(&c.name))
    };
    let takes = |c: &Family| here.iter().all(|n| n.set.iter().all(|s| c.param(&s.0).is_some_and(|q| q.formula.is_none())));
    let mut out = vec![];
    for c in f.ext.children.iter().filter(|c| mine.contains(&c.name) || !taken(c) && takes(c)) {
        if c.types.is_empty() {
            out.push(c.name.clone());
        }
        out.extend(c.types.iter().map(|t| format!("{}:{}", c.name, t.name)));
    }
    out
}

/// Declared ranges in which the family breaks; returns the parameters whose range was not tried
/// to its end for want of work.
fn ranges(f: &Family, base: &[(String, Value)], work: &mut usize, out: &mut Vec<String>) -> Vec<String> {
    let mut left = vec![];
    for l in &f.limits {
        let Some(p) = f.param(&l.param).filter(|p| p.formula.is_none()) else { continue };
        let Some((from, to, steps)) = super::define::sweep_range(f, l) else { continue };
        let mut tried: Vec<(f64, Option<String>)> = vec![];
        for k in 0..=steps {
            if *work == 0 || cancel::requested() {
                left.push(p.name.clone());
                break;
            }
            let x = from + (to - from) * k as f64 / steps as f64;
            let o = super::flex::try_check(f, base, &[(p.name.clone(), Value::Num(x))]);
            *work = work.saturating_sub(o.built.as_ref().map_or(1, |b| b.mesh.triangles.len()) + super::smooth::take_spent());
            tried.push((x, o.failure.map(|e| e.to_string())));
        }
        let Some((x, Some(e))) = tried.iter().find(|t| t.1.is_some()) else { continue };
        let more = tried.iter().filter(|t| t.1.is_some()).count() - 1;
        let more = if more > 0 { format!(" and {more} more of the values tried") } else { String::new() };
        let said = |x: f64| said(p.kind, x);
        let good = tried.split(|t| t.1.is_some()).max_by_key(|g| g.len()).filter(|g| !g.is_empty());
        let good = good.map_or("no value tried builds".into(), |g| format!("{} to {} builds", said(g[0].0), said(g[g.len() - 1].0)));
        out.push(format!(
            "parameter {} breaks inside its range {} to {}: at {}{more}: {e}. {good}: narrow min and max to what builds, or make the parts follow it",
            p.name, said(from), said(to), said(*x)
        ));
    }
    left
}

/// Each range may hold alone and the family still break with every size at its least or greatest.
fn corners(f: &Family, base: &[(String, Value)], work: &mut usize, out: &mut Vec<String>) {
    let both: Vec<(&Param, f64, f64)> = f
        .limits
        .iter()
        .filter_map(|l| Some((f.param(&l.param).filter(|p| p.formula.is_none())?, l.min?, l.max?)))
        .collect();
    if both.len() < 2 {
        return;
    }
    for (word, least) in [("least", true), ("greatest", false)] {
        let at: Vec<(&Param, f64)> = both.iter().map(|&(p, a, b)| (p, if least { a } else { b })).collect();
        let vals: Vec<(String, Value)> = at.iter().map(|&(p, x)| (p.name.clone(), Value::Num(x))).collect();
        if *work == 0 || cancel::requested() {
            return;
        }
        let o = super::flex::try_check(f, base, &vals);
        *work = work.saturating_sub(o.built.as_ref().map_or(1, |b| b.mesh.triangles.len()) + super::smooth::take_spent());
        let Some(e) = o.failure else { continue };
        let sizes: Vec<String> = at.iter().take(LISTED).map(|&(p, x)| format!("{} {}", p.name, said(p.kind, x))).collect();
        out.push(format!(
            "with every limited parameter at its {word} value ({}) the family breaks: {e}. Narrow min and max, or make the parts follow them",
            sizes.join(", ")
        ));
    }
}

/// The facts of `f`: every type measured at fine detail, every state checked part by part.
pub fn facts(f: &Family) -> Facts {
    // trials built outside a check are not this family's work
    super::smooth::take_spent();
    let mut out = Facts::default();
    let mut types: Vec<(String, Vec<(String, Value)>)> = f.types.iter().map(|t| (t.name.clone(), t.values.clone())).collect();
    if types.is_empty() {
        types.push(("default values".into(), vec![]));
    }
    let mut check: Vec<String> = vec![];
    let mut never: Vec<String> = f.solids.iter().map(|s| s.name.clone()).collect();
    // the types whose parts are checked: which, and as built
    let mut kept: Vec<(usize, Resolved, Built)> = vec![];
    let mut held = 0;
    let mut look = Look { contact: CONTACT_WORK, overlap: OVERLAP_WORK, seen: vec![], found: vec![], left: vec![] };
    let title = |k: usize| if f.types.is_empty() { types[k].0.clone() } else { format!("type {}", types[k].0) };
    let mut beyond: Vec<String> = vec![];
    let mut placed: Option<String> = None;
    let mut read = 0;
    for (k, (name, vals)) in types.iter().enumerate() {
        if cancel::requested() {
            break;
        }
        let built = f.resolve(vals, &[]).and_then(|r| Ok((f.build_shown(&r, Lod::Fine)?, r)));
        // a body cut under a stop comes back uncut
        if cancel::requested() {
            break;
        }
        read += 1;
        let (b, r) = match built {
            Ok(x) => x,
            Err(e) => {
                check.push(format!("type {name} breaks: {e}"));
                if out.types.len() < TYPES_READ {
                    out.types.push(TypeFact { name: name.clone(), bx: [[0.0; 3]; 2], volume: 0.0, parts: vec![], broken: Some(e.to_string()) });
                }
                continue;
            }
        };
        never.retain(|n| r.hidden.contains(n));
        let mut parts: Vec<PartFact> = vec![];
        for x in bodies(&b) {
            let p = &b.parts[x.part];
            let one: [f64; 3] = std::array::from_fn(|k| x.bx[1][k] - x.bx[0][k]);
            match parts.iter_mut().find(|q| q.name == p.name) {
                Some(q) => {
                    q.copies += 1;
                    q.one = std::array::from_fn(|k| q.one[k].min(one[k]));
                    q.most = std::array::from_fn(|k| q.most[k].max(one[k]));
                    q.bx = join(&q.bx, &x.bx);
                    q.volume += p.volume;
                }
                None => parts.push(PartFact { name: p.name.clone(), copies: 1, one, most: one, bx: x.bx, volume: p.volume }),
            }
        }
        let bx = parts.iter().map(|p| p.bx).reduce(|a, b| join(&a, &b)).unwrap_or([[0.0; 3]; 2]);
        let (s, bad) = side(f, &r, &bx);
        if out.side.is_empty() {
            out.side = s;
        }
        if placed.is_none() {
            placed = bad.map(|m| if types.len() > 1 { format!("type {name}: {m}") } else { m });
        }
        if out.types.len() < TYPES_READ {
            out.types.push(TypeFact { name: name.clone(), bx, volume: b.volume, parts, broken: None });
        }
        held += b.mesh.triangles.len();
        if kept.is_empty() || kept.len() < TYPES_CHECKED && held <= HELD {
            kept.push((k, r, b));
        } else {
            beyond.push(title(k));
        }
    }
    out.types_more = read - out.types.len();
    let mut skipped = vec![];
    if read < types.len() {
        let names: Vec<&str> = types[read..].iter().take(LISTED).map(|t| t.0.as_str()).collect();
        let more = types.len() - read - names.len();
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        skipped.push(format!("types {}{more}", names.join(", ")));
        never.clear();
    }
    check.extend(placed);
    // only a category says what a thing is: it decides cutting, hosting and schedules
    if f.category == Category::Generic {
        // the last word says what it is: a door handle is no door
        let last = f.name.split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).next_back().map(str::to_lowercase);
        if let Some((w, cat)) = last.as_deref().and_then(named_kind) {
            check.push(format!("the name says {w} but the category is generic: use category {cat}"));
        }
    }
    if let Some((k, r, b)) = kept.first() {
        look.state(f, &title(*k), r, b);
    }
    // told after what is found in the states
    let mut late: Vec<String> = vec![];
    let mut work = TRIAL_WORK;
    let gone: Vec<String> = never
        .into_iter()
        .filter(|n| {
            // an instance switch that is off by default hides on purpose
            let mut v = vec![];
            f.ext.visible.iter().filter(|x| x.0 == *n).for_each(|x| x.1.vars(&mut v));
            !v.iter().any(|x| f.param(x).is_some_and(|p| p.instance))
        })
        .collect();
    if !gone.is_empty() {
        late.push(format!("hidden in every type: {}. Check their visible condition", gone.join(", ")));
    }
    step("parameters that change nothing or break it", &mut late, &mut skipped, |c| idle_params(f, &types[..types.len().min(4)], &mut work, c));
    for (k, r, b) in kept.iter().skip(1) {
        look.state(f, &title(*k), r, b);
    }
    look.left.extend(beyond);
    if let Some(k) = kept.first().map(|x| x.0) {
        let of = if types.len() > 1 { format!("{} ", title(k)) } else { String::new() };
        for (n, s) in settings(f, &of, &types[k].1).into_iter().enumerate() {
            if kept.len() + n >= STATES_CHECKED || work == 0 || cancel::requested() {
                look.left.push(s.name);
                continue;
            }
            let built = f.resolve(&s.vals, &s.inst).and_then(|r| Ok((f.build_shown(&r, Lod::Fine)?, r)));
            if cancel::requested() {
                look.left.push(s.name);
                continue;
            }
            match built {
                Ok((b, r)) => {
                    work = work.saturating_sub(b.mesh.triangles.len());
                    look.state(f, &s.name, &r, &b);
                }
                Err(e) => {
                    let near = format!("parameter {} breaks ", s.param);
                    late.retain(|c| !c.starts_with(&near));
                    check.push(format!("{}: the family breaks: {e}", s.name));
                }
            }
        }
        let mut untried = vec![];
        let mut broken = vec![];
        step("ranges that break", &mut broken, &mut skipped, |c| {
            untried = ranges(f, &types[k].1, &mut work, c);
        });
        if broken.is_empty() {
            step("all sizes at their ends", &mut broken, &mut skipped, |c| corners(f, &types[k].1, &mut work, c));
        }
        if !untried.is_empty() && !cancel::requested() {
            skipped.push(format!("the whole range of {}", names(&untried, LISTED)));
        }
        late.retain(|c| {
            let near = c.strip_prefix("parameter ").and_then(|c| c.split_once(" breaks the family near"));
            !near.is_some_and(|(p, _)| broken.iter().any(|b| b.starts_with(&format!("parameter {p} breaks inside"))))
        });
        check.extend(broken);
    }
    check.extend(look.tell());
    check.append(&mut late);
    if !look.left.is_empty() {
        skipped.push(format!("the check for parts that float or cross and cuts of nothing: {}", names(&look.left, LISTED)));
    }
    out.skipped = skipped;
    out.check_more = check.len().saturating_sub(LISTED);
    check.truncate(LISTED);
    out.check = check;
    out
}

/// Cuts that take nothing from the product.
fn empty_cuts(f: &Family, r: &Resolved, bs: &[Body], out: &mut Vec<String>) {
    // one that names its bodies is checked by the build
    for s in f.solids.iter().filter(|s| s.void && s.cuts.is_none() && !r.hidden.contains(&s.name)) {
        let one = Family { solids: vec![s.clone()], ..f.clone() };
        let Ok(ms) = one.void_meshes(r, Lod::Coarse) else { continue };
        let cuts: Vec<Bx> = ms.iter().map(|m| box_of(&m.positions)).collect();
        let hit: Vec<&Body> = bs.iter().filter(|b| cuts.iter().any(|c| gap(c, &b.bx) < -1e-6)).collect();
        if f.hosting == Hosting::Wall {
            // an opening passes the wall axis; a cut on one side of it was meant for the product
            let aside = cuts.iter().all(|c| c[0][1] > 1e-6 || c[1][1] < -1e-6);
            let door = matches!(f.category, Category::Door | Category::Window);
            if !door || aside && !hit.is_empty() {
                out.push(format!("cut {} takes nothing from the product: in a family hosted by a wall a void stands for the opening; say what it cuts: cuts [\"Part\"], or [\"host\"] for a hole or a niche in the wall", s.name));
            }
        } else if hit.is_empty() {
            out.push(format!("cut {} takes nothing: it meets no part; check its z range and dir", s.name));
        }
    }
}

#[path = "expect.rs"]
pub mod expect;

#[cfg(test)]
#[path = "facts_tests.rs"]
mod tests;
