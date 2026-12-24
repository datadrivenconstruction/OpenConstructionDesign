// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The way of every movable part of the building against everything around it (`swing` check).
//! The geometry and its error are in `ddc_geom::swing`; this gathers the model.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use ddc_geom::component::joint::{JointKind, Rigid, KEY};
use ddc_geom::component::{Built, Family, Lod, Motion, Resolved, Value};
use ddc_geom::math::{v3, V3};
use ddc_geom::mep::clash::{Aabb, Bvh};
use ddc_geom::swing::{self, clear_width, Moving, Other, Path, Tri};

use crate::mep::{ClashHit, ClashParams, ClashSide, ElKey, CLASH_CATS};
use crate::{ContentMark, Error, Model};

/// Check key of the entries in the clash list.
pub const SWING_TEST: &str = "swing";

/// One free joint of one placed part, from the drawn position towards one of its limits.
#[derive(Clone, Debug, PartialEq)]
pub struct SwingFound {
    pub comp: i64,
    pub joint: String,
    pub kind: JointKind,
    pub level: Option<i64>,
    /// Drawn position, the limit and how far it gets, rad or m.
    pub rest: f64,
    pub end: f64,
    pub reached: f64,
    /// First meeting with each element in the way, nearest first: element, position, point.
    pub hits: Vec<(ElKey, f64, [f64; 3])>,
    /// Doors: free width of the opening where the joint gets to, m.
    pub clear_width: Option<f64>,
    /// Its formulas give no bound on the travel: nothing is said about this way.
    pub unchecked: bool,
}

impl SwingFound {
    pub fn blocked(&self) -> bool {
        !self.hits.is_empty()
    }

    /// `Swing 64°/90°`, `Pull 250/450 mm`: the same in every language.
    pub fn note(&self) -> String {
        if self.unchecked {
            return format!("{} ?", self.joint);
        }
        match self.kind {
            JointKind::Hinge => format!("{} {:.0}°/{:.0}°", self.joint, self.reached.to_degrees(), self.end.to_degrees()),
            JointKind::Slide => format!("{} {:.0}/{:.0} mm", self.joint, self.reached * 1000.0, self.end * 1000.0),
        }
    }
}

/// What one family looks like with these values, shared by every placement of them.
struct Shape {
    family: Family,
    resolved: Resolved,
    motion: Motion,
    built: Built,
    /// Triangles of each body in family coordinates.
    bodies: Vec<Vec<Tri>>,
    joints: Vec<Option<usize>>,
}

struct Placed {
    id: i64,
    level: Option<i64>,
    place: Rigid,
    shape: Arc<Shape>,
}

struct Obstacle {
    key: ElKey,
    /// The drawn position of a way that cannot be checked: in the way of others only.
    others_only: bool,
    tris: Vec<Tri>,
}

/// A moving part whose way a clash result does not cover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unchecked {
    pub comp: i64,
    /// Its formulas give no bound on the travel, so the path check cannot do it either.
    pub unbounded: bool,
}

/// Message keys of the findings for [`Unchecked`] parts.
pub const MOTION_SKIPPED: &str = "ai.check.motion_skipped";
pub const MOTION_UNBOUNDED: &str = "ai.check.motion_unbounded";

pub const MOTION_BLOCKED: &str = "ai.check.motion_blocked";

/// A checked part that meets something on its way.
#[derive(Clone, Debug, PartialEq)]
pub struct SwingBlocked {
    pub comp: i64,
    /// What it meets, nearest first.
    pub meets: Vec<ElKey>,
    /// `Swing 64°/90°`, one for each blocked way.
    pub note: String,
}

/// What the last path check of one part met, to mark it while the part is moved for a look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SwingContacts {
    /// Every way was followed: where nothing is listed, nothing was met.
    pub whole: bool,
    /// Joint, drawn position, element met, the position where it is first met and the limit of
    /// the way it was met on.
    pub ways: Vec<(String, f64, ElKey, f64, f64)>,
}

/// A placed part with joints as its family draws it, and the positions a person saved.
pub struct CompMotion {
    pub motion: Motion,
    pub drawn: Built,
    pub saved: Vec<(String, f64)>,
}

/// Per part: the state of the model its ways were checked at, and what was in them. Kept for the
/// open model only: any edit of its content makes every part unchecked again, since the check does
/// not record which elements were near.
#[derive(Default)]
pub(crate) struct Seen(Mutex<HashMap<i64, Checked>>);

struct Checked {
    mark: ContentMark,
    /// Every way was followed; else what was met is kept but the part stays listed as not checked.
    whole: bool,
    meets: Vec<ElKey>,
    note: String,
    ways: Vec<(String, f64, ElKey, f64, f64)>,
}

/// Owns everything the check reads, so it can run off the interface thread.
pub struct SwingInput {
    movers: Vec<Placed>,
    /// `placed` index of the movers to report; the others only stand in the way.
    asked: Vec<usize>,
    still: Vec<Obstacle>,
}

fn boxed(tris: &[Tri]) -> Aabb {
    Aabb::of(tris.iter().flatten().copied())
}

fn grown(b: Aabb, by: f64) -> Aabb {
    let d = v3(by, by, by);
    Aabb { min: b.min - d, max: b.max + d }
}

/// One free joint of one placement with the bodies it moves.
struct Run<'a> {
    path: Path<'a>,
    /// (body, its moving triangles)
    bodies: Vec<(u32, Vec<Moving>)>,
    /// The box of everywhere it can be.
    reach: Aabb,
}

fn run_of(p: &Placed, driver: usize, end: f64) -> Run<'_> {
    let s = &p.shape;
    let path = Path::new(&s.motion, p.place, driver, end);
    if !path.checkable() {
        return Run { path, bodies: vec![], reach: Aabb::of([v3(0.0, 0.0, 0.0)]) };
    }
    let moving: HashSet<usize> = (0..s.motion.joints.len()).filter(|&k| path.moves(k)).collect();
    let bodies: Vec<(u32, Vec<Moving>)> = s
        .joints
        .iter()
        .enumerate()
        .filter_map(|(b, j)| Some((b, (*j)?)))
        .filter(|(_, j)| moving.contains(j))
        .map(|(b, j)| (b as u32, swing::shrunk(j, b as u32, &s.bodies[b])))
        .collect();
    let mut pts = vec![];
    for m in bodies.iter().flat_map(|b| &b.1) {
        let (t, far) = path.reach(m);
        let d = v3(far, far, far);
        pts.extend(t.iter().flat_map(|p| [*p - d, *p + d]));
    }
    let reach = if pts.is_empty() { Aabb::of([v3(0.0, 0.0, 0.0)]) } else { grown(Aabb::of(pts), 0.05) };
    Run { path, bodies, reach }
}

impl Run<'_> {
    /// Meets the still triangles `tris` before `until`; bodies that already touch them are left out.
    fn against(&self, tris: &[Tri], mut until: f64) -> Option<swing::Contact> {
        let near: Vec<&Tri> = tris.iter().filter(|t| boxed(std::slice::from_ref(*t)).overlaps(&self.reach)).collect();
        if near.is_empty() {
            return None;
        }
        let mut found = None;
        for (_, body) in &self.bodies {
            if body.iter().any(|m| near.iter().any(|t| swing::meets_drawn(&self.path, m, t))) {
                continue;
            }
            for m in body {
                for t in &near {
                    if let Some(c) = swing::first_contact(&self.path, m, Other::Still(t), until) {
                        (until, found) = (c.u, Some(c));
                    }
                }
            }
        }
        found
    }

    /// The same against the moving bodies of another placement, at any of their positions.
    fn against_moving(&self, other: &Run, mut until: f64) -> Option<swing::Contact> {
        if !self.reach.overlaps(&other.reach) {
            return None;
        }
        let drawn: Vec<Tri> = {
            let f = other.path.frames(0.0);
            other.bodies.iter().flat_map(|b| &b.1).map(|m| m.tri.map(|q| f[m.joint].point(q))).collect()
        };
        let mut found = None;
        for (_, body) in &self.bodies {
            if body.iter().any(|m| drawn.iter().any(|t| swing::meets_drawn(&self.path, m, t))) {
                continue;
            }
            for m in body {
                for o in other.bodies.iter().flat_map(|b| &b.1) {
                    if let Some(c) = swing::first_contact(&self.path, m, Other::Moving(&other.path, o), until) {
                        (until, found) = (c.u, Some(c));
                    }
                }
            }
        }
        found
    }
}

/// (free joint, limit) pairs of a motion: both ways where the drawn position is in between.
fn ways(m: &Motion) -> Vec<(usize, f64)> {
    let mut out = vec![];
    for (k, j) in m.joints.iter().enumerate().filter(|x| !x.1.driven()) {
        for end in [j.max, j.min] {
            if (end - j.rest).abs() > 1e-9 {
                out.push((k, end));
            }
        }
    }
    out
}

/// Free width of a door's opening with its parts at `values`: the void it cuts in the wall, or
/// its own width, less what stands in the way between 15 % and 85 % of the height.
fn door_width(s: &Shape, values: &[f64]) -> Option<f64> {
    if s.family.category.name() != "door" {
        return None;
    }
    let voids = s.family.void_meshes(&s.resolved, Lod::Coarse).unwrap_or_default();
    let frame = match voids.iter().flat_map(|m| m.positions.iter().copied()).collect::<Vec<V3>>() {
        v if v.is_empty() => Aabb::of(s.bodies.iter().flatten().flatten().copied()),
        v => Aabb::of(v),
    };
    let h = frame.max.z - frame.min.z;
    let at = s.motion.frames(values);
    let posed = s.bodies.iter().zip(&s.joints).flat_map(|(tris, j)| {
        let f = j.map_or(Rigid::ID, |j| at[j]);
        tris.iter().map(move |t| t.map(|p| f.point(p)))
    });
    Some(clear_width(posed, frame.min.x, frame.max.x, frame.min.z + 0.15 * h, frame.min.z + 0.85 * h))
}

impl SwingInput {
    /// Number of joint ways to check.
    pub fn len(&self) -> usize {
        self.asked.iter().map(|&k| ways(&self.movers[k].shape.motion).len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `progress(done, of)` returning false stops the check; what was done is returned.
    pub fn run(&self, progress: &dyn Fn(usize, usize) -> bool) -> Vec<SwingFound> {
        let tree = Bvh::build(&self.still.iter().map(|o| boxed(&o.tris)).collect::<Vec<_>>());
        // every way of every mover, to meet each other's
        let runs: Vec<Vec<Run>> = self
            .movers
            .iter()
            .map(|p| ways(&p.shape.motion).into_iter().map(|(k, end)| run_of(p, k, end)).collect())
            .collect();
        let reach: Vec<Aabb> = runs
            .iter()
            .map(|r| r.iter().map(|r| r.reach).reduce(|a, b| a.union(&b)).unwrap_or(Aabb::of([v3(0.0, 0.0, 0.0)])))
            .collect();
        let movers = Bvh::build(&reach);
        let (total, mut done, mut out) = (self.len(), 0, vec![]);
        let mut near = vec![];
        for &k in &self.asked {
            let p = &self.movers[k];
            for run in &runs[k] {
                if !progress(done, total) {
                    // a part checked only one way is not reported
                    out.retain(|f: &SwingFound| f.comp != p.id);
                    return out;
                }
                done += 1;
                let joint = &p.shape.motion.joints[run.path.driver];
                if !run.path.checkable() {
                    out.push(SwingFound {
                        comp: p.id,
                        joint: joint.name.clone(),
                        kind: joint.kind,
                        level: p.level,
                        rest: joint.rest,
                        end: run.path.end,
                        reached: joint.rest,
                        hits: vec![],
                        clear_width: None,
                        unchecked: true,
                    });
                    continue;
                }
                let mut hits: Vec<(ElKey, f64, [f64; 3])> = vec![];
                let mut add = |key: ElKey, c: swing::Contact| match hits.iter_mut().find(|h| h.0 == key) {
                    Some(h) if c.u < h.1 => (h.1, h.2) = (c.u, [c.at.x, c.at.y, c.at.z]),
                    Some(_) => {}
                    None => hits.push((key, c.u, [c.at.x, c.at.y, c.at.z])),
                };
                near.clear();
                tree.query(&run.reach, &mut near);
                near.sort_unstable();
                for &i in &near {
                    let o = &self.still[i];
                    if o.others_only && o.key.1 == p.id {
                        continue;
                    }
                    // its own static bodies count too: a lid must not pass through its box
                    if let Some(c) = run.against(&o.tris, 1.0) {
                        add(o.key.clone(), c);
                    }
                }
                near.clear();
                movers.query(&run.reach, &mut near);
                near.sort_unstable();
                for &i in &near {
                    if i == k {
                        continue;
                    }
                    for other in &runs[i] {
                        if let Some(c) = run.against_moving(other, 1.0) {
                            add(("comp".to_string(), self.movers[i].id), c);
                        }
                    }
                }
                hits.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
                let u = hits.first().map_or(1.0, |h| h.1);
                for h in &mut hits {
                    h.1 = run.path.value(h.1);
                }
                out.push(SwingFound {
                    comp: p.id,
                    joint: joint.name.clone(),
                    kind: joint.kind,
                    level: p.level,
                    rest: joint.rest,
                    end: run.path.end,
                    reached: run.path.value(u),
                    hits,
                    clear_width: door_width(&p.shape, &run.path.values(u)),
                    unchecked: false,
                });
            }
        }
        progress(done, total);
        out
    }
}

impl Model {
    /// Placed parts whose family has joints, the elements around them, ready to check off the
    /// interface thread. `only`: report these parts (all the others still stand in the way).
    pub fn swing_input(&self, only: Option<&[i64]>) -> Result<SwingInput, Error> {
        self.swing_input_with(only, &|_, _, _| true)
    }

    /// [`Self::swing_input`] in named steps (job stage keys). `progress(stage, done, of)` returning
    /// false ends it with [`Error::Cancelled`]; `of` 0: the step counts by [`crate::with_ticks`].
    pub fn swing_input_with(
        &self,
        only: Option<&[i64]>,
        progress: &dyn Fn(&'static str, usize, usize) -> bool,
    ) -> Result<SwingInput, Error> {
        // a step cut short by a cancel gives part of its result: never go on with it
        let step = |stage: &'static str, done: usize, of: usize| {
            if progress(stage, done, of) {
                Ok(())
            } else {
                Err(Error::Cancelled)
            }
        };
        let (mut movers, mut shapes) = (vec![], HashMap::<(i64, String), Option<Arc<Shape>>>::new());
        let rows = self.motion_rows()?;
        let mut ids = HashSet::new();
        let total = rows.len();
        for (n, (id, ctype, vals, level)) in rows.into_iter().enumerate() {
            step("job.stage.plan", n, total)?;
            let key = (ctype, vals);
            let shape = match shapes.get(&key) {
                Some(s) => s.clone(),
                None => {
                    let s = self.shape_of(id)?;
                    shapes.insert(key, s.clone());
                    s
                }
            };
            if let Some(shape) = shape {
                ids.insert(id);
                movers.push(Placed { id, level, place: Rigid::ID, shape });
            }
        }
        if movers.is_empty() {
            return Ok(SwingInput { movers, asked: vec![], still: vec![] });
        }
        step("job.stage.meshes", 0, 0)?;
        let placed: HashMap<i64, Rigid> = self
            .component_scene_of(Lod::Coarse, &ids)?
            .instances
            .iter()
            .map(|i| {
                let m = i.matrix();
                let row = |r: usize| [m[r * 4], m[r * 4 + 1], m[r * 4 + 2]];
                (i.id, Rigid { m: [row(0), row(1), row(2)], t: v3(m[3], m[7], m[11]) })
            })
            .collect();
        step("job.stage.kernel", 0, 0)?;
        movers.retain_mut(|p| placed.get(&p.id).map(|x| p.place = *x).is_some());
        let all = ClashSide::cats(&CLASH_CATS);
        let input = self.clash_input(&ClashParams { a: all, ..ClashParams::default() })?;
        let mut still: Vec<Obstacle> = input
            .soups()
            .into_iter()
            .filter(|(k, _)| !(k.0 == "comp" && ids.contains(&k.1)))
            .map(|(key, tris)| Obstacle { key, others_only: false, tris })
            .collect();
        // a movable part stands in the way with what it does not move
        for (n, p) in movers.iter().enumerate() {
            step("job.stage.kernel", n, movers.len())?;
            let s = &p.shape;
            let placed_bodies = |jointed: bool| -> Vec<Tri> {
                s.bodies
                    .iter()
                    .zip(&s.joints)
                    .filter(|x| x.1.is_some() == jointed)
                    .flat_map(|x| x.0.iter().map(|t| t.map(|q| p.place.point(q))))
                    .collect()
            };
            let unbounded = ways(&s.motion).into_iter().any(|(k, end)| !Path::new(&s.motion, p.place, k, end).checkable());
            for (others_only, tris) in [(false, placed_bodies(false)), (true, if unbounded { placed_bodies(true) } else { vec![] })] {
                if !tris.is_empty() {
                    still.push(Obstacle { key: ("comp".to_string(), p.id), others_only, tris });
                }
            }
        }
        let asked = (0..movers.len()).filter(|&k| only.is_none_or(|o| o.contains(&movers[k].id))).collect();
        Ok(SwingInput { movers, asked, still })
    }

    /// Family, values without the saved positions, joints, bodies where the family draws them
    /// and the saved positions; `None` without joints.
    #[allow(clippy::type_complexity)]
    fn drawn_of(&self, id: i64) -> Result<Option<(Family, Resolved, Motion, Built, Vec<(String, f64)>)>, Error> {
        let (family, mut resolved, mut built) = self.build_component(id, Lod::Medium)?;
        if !family.has_joints() {
            return Ok(None);
        }
        // the way starts where the family is drawn, not where a person left the part
        let saved: Vec<(String, f64)> = resolved.nums.iter().filter_map(|(k, q)| Some((k.strip_prefix(KEY)?.to_string(), q.v))).collect();
        if !saved.is_empty() {
            resolved.nums.retain(|k, _| !k.starts_with(KEY));
            built = family
                .build_lenient_shown(&resolved, Lod::Medium)
                .map_err(|e| Error::Invalid(e.to_string()))?
                .0;
        }
        let motion = family.motion(&resolved).map_err(|e| Error::Invalid(e.to_string()))?;
        Ok((!motion.is_empty()).then_some((family, resolved, motion, built, saved)))
    }

    /// Whether the family of part `id` has joints; builds no geometry.
    pub fn comp_has_joints(&self, id: i64) -> bool {
        self.resolve_component(id).is_ok_and(|(family, _)| family.has_joints())
    }

    pub fn comp_motion(&self, id: i64) -> Result<Option<CompMotion>, Error> {
        Ok(self.drawn_of(id)?.map(|(_, _, motion, drawn, saved)| CompMotion { motion, drawn, saved }))
    }

    /// Saves joint positions (rad or m) on this instance only, as one change.
    pub fn comp_set_joints(&mut self, id: i64, positions: &[(String, f64)]) -> Result<(), Error> {
        let mut s = self.component(id)?;
        for (joint, v) in positions {
            let key = format!("{KEY}{joint}");
            s.values.retain(|x| x.0 != key);
            s.values.push((key, Value::Num(*v)));
        }
        self.mep_update_device(id, &s)
    }

    /// What the last path check met on the ways of part `id`; `None`: not checked since the
    /// last change of the model.
    pub fn swing_contacts(&self, id: i64) -> Result<Option<SwingContacts>, Error> {
        let now = self.swing_mark()?;
        let seen = self.swing_seen.0.lock().unwrap_or_else(|e| e.into_inner());
        Ok(seen.get(&id).filter(|s| s.mark == now).map(|s| SwingContacts { whole: s.whole, ways: s.ways.clone() }))
    }

    fn shape_of(&self, id: i64) -> Result<Option<Arc<Shape>>, Error> {
        let Some((family, resolved, motion, built, _)) = self.drawn_of(id)? else {
            return Ok(None);
        };
        let mut bodies = vec![Vec::new(); built.parts.len()];
        for (t, f) in built.mesh.triangles.iter().zip(&built.mesh.face_of) {
            if let Some(b) = bodies.get_mut(*f as usize) {
                b.push(t.map(|i| built.mesh.positions[i as usize]));
            }
        }
        let joints = built.parts.iter().map(|p| motion.joint_of(&p.name)).collect();
        Ok(Some(Arc::new(Shape { family, resolved, motion, built, bodies, joints })))
    }

    /// The joints of instance `id` where the family is drawn, not where a person left the part.
    fn motion_of(&self, id: i64) -> Result<Motion, Error> {
        let (family, mut resolved) = self.resolve_component(id)?;
        resolved.nums.retain(|k, _| !k.starts_with(KEY));
        family.motion(&resolved).map_err(|e| Error::Invalid(e.to_string()))
    }

    /// The state a path check is made at: take it before [`Self::swing_input`].
    pub fn swing_mark(&self) -> Result<ContentMark, Error> {
        self.content_mark(&["clash_item"])
    }

    /// Keeps as checked every part `found` reports on all of whose ways were followed; `mark` is
    /// the state the check read.
    pub fn swing_checked(&self, mark: ContentMark, found: &[SwingFound]) {
        let mut parts = HashMap::<i64, Checked>::new();
        for f in found {
            let p = parts.entry(f.comp).or_insert_with(|| Checked { mark, whole: true, meets: vec![], note: String::new(), ways: vec![] });
            p.whole &= !f.unchecked;
            p.ways.extend(f.hits.iter().map(|h| (f.joint.clone(), f.rest, h.0.clone(), h.1, f.end)));
            if f.blocked() {
                let sep = if p.note.is_empty() { "" } else { ", " };
                p.note = format!("{}{sep}{}", p.note, f.note());
                for h in &f.hits {
                    if !p.meets.contains(&h.0) {
                        p.meets.push(h.0.clone());
                    }
                }
            }
        }
        let mut seen = self.swing_seen.0.lock().unwrap_or_else(|e| e.into_inner());
        seen.extend(parts);
    }

    /// The checked parts that are in something's way, by id; none that the model changed since.
    pub fn swing_blocked(&self) -> Result<Vec<SwingBlocked>, Error> {
        let now = self.swing_mark()?;
        let seen = self.swing_seen.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<SwingBlocked> = seen
            .iter()
            .filter(|(_, s)| s.mark == now && !s.meets.is_empty())
            .map(|(&comp, s)| SwingBlocked { comp, meets: s.meets.clone(), note: s.note.clone() })
            .collect();
        out.sort_by_key(|b| b.comp);
        Ok(out)
    }

    /// The moving parts a clash result says nothing about beyond the drawn position, by id: all
    /// that the path check has not followed since the last edit.
    pub fn swing_unchecked(&self) -> Result<Vec<Unchecked>, Error> {
        let now = self.swing_mark()?;
        let mut jointed = HashMap::<i64, bool>::new();
        let mut seen = HashMap::<(i64, String), Option<bool>>::new();
        let mut out = vec![];
        for (id, ctype, vals, _) in self.motion_rows()? {
            let has = match jointed.get(&ctype) {
                Some(&h) => h,
                None => {
                    let fid: i64 = self.db.query_row("SELECT family FROM comp_type WHERE id=?1", [ctype], |r| r.get(0))?;
                    let h = self.family(fid)?.has_joints();
                    jointed.insert(ctype, h);
                    h
                }
            };
            if !has {
                continue;
            }
            let state = match seen.get(&(ctype, vals.clone())) {
                Some(&s) => s,
                None => {
                    // values and joints only, no geometry: the interface thread asks this
                    let s = match self.motion_of(id) {
                        Ok(motion) => {
                            let w = ways(&motion);
                            let unbounded = w.iter().any(|&(k, end)| !Path::new(&motion, Rigid::ID, k, end).checkable());
                            (!w.is_empty()).then_some(unbounded)
                        }
                        // a part whose values do not resolve is not checked either
                        Err(_) => Some(false),
                    };
                    seen.insert((ctype, vals), s);
                    s
                }
            };
            let checked = self.swing_seen.0.lock().unwrap_or_else(|e| e.into_inner()).get(&id).is_some_and(|s| s.mark == now && s.whole);
            match state {
                Some(unbounded) if unbounded || !checked => out.push(Unchecked { comp: id, unbounded }),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Writes the blocked ways into the clash list (one row for a part and what it meets), the
    /// position reached as the note unless a person wrote one. Returns the entries found.
    pub fn swing_record(&mut self, found: &[SwingFound]) -> Result<usize, Error> {
        let mut hits: Vec<ClashHit> = vec![];
        let mut notes: Vec<(ElKey, ElKey, String)> = vec![];
        for f in found {
            let me = ("comp".to_string(), f.comp);
            for (other, value, at) in &f.hits {
                let pair = |a: &ElKey, b: &ElKey| (a == &me && b == other) || (a == other && b == &me);
                if hits.iter().any(|h| pair(&h.a, &h.b)) {
                    continue;
                }
                hits.push(ClashHit { a: me.clone(), b: other.clone(), volume: 0.0, lo: *at, hi: *at, level: f.level });
                notes.push((me.clone(), other.clone(), SwingFound { reached: *value, ..f.clone() }.note()));
            }
        }
        // a part not checked this time keeps what was found before
        let checked: HashSet<i64> =
            found.iter().map(|f| f.comp).filter(|c| !found.iter().any(|f| f.comp == *c && f.unchecked)).collect();
        let mut jointed = HashMap::<i64, bool>::new();
        let mut pending = HashSet::new();
        for (id, ctype, _, _) in self.motion_rows()? {
            if checked.contains(&id) {
                continue;
            }
            let has = match jointed.get(&ctype) {
                Some(&h) => h,
                None => {
                    // a part with no way to check never reports, so it holds nothing back
                    let h = self.motion_of(id).is_ok_and(|m| !ways(&m).is_empty());
                    jointed.insert(ctype, h);
                    h
                }
            };
            if has {
                pending.insert(id);
            }
        }
        let gone = |a: &ElKey, b: &ElKey| ![a, b].iter().any(|k| k.0 == "comp" && pending.contains(&k.1));
        self.clash_merge_of(SWING_TEST, &hits, &gone)?;
        for (a, b, note) in notes {
            self.clash_note(SWING_TEST, &a, &b, &note)?;
        }
        Ok(hits.len())
    }
}
