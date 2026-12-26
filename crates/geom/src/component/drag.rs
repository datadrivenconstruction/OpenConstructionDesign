// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Dragging the size of a family: which parameters move the shape and where their arrows go,
//! snapping and limits, and rebuilds that run beside the window with only the newest value counting.

use super::{Built, Family, Kind, Lod, Value};
use crate::math::V3;
use std::sync::Arc;
use web_time::{Duration, Instant};

/// A parameter whose value moves a side of a body.
#[derive(Clone, Debug, PartialEq)]
pub struct Handle {
    pub param: String,
    pub value: f64,
    /// 0 x, 1 y, 2 z, in family coordinates.
    pub axis: usize,
    /// The side that stays and the side the pointer holds.
    pub fixed: V3,
    pub moving: V3,
    /// Metres the held side moves for one metre of the parameter.
    pub speed: f64,
}

/// The limit a value stopped at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub bound: f64,
    pub upper: bool,
}

const MAX_HANDLES: usize = 8;
const MAX_PROBED: usize = 24;

fn comp(v: V3, k: usize) -> f64 {
    [v.x, v.y, v.z][k]
}

/// Box of each body of a picture, by its part index.
fn boxes(b: &Built) -> Vec<Option<[V3; 2]>> {
    let mut out: Vec<Option<[V3; 2]>> = vec![None; b.parts.len()];
    for (t, part) in b.mesh.triangles.iter().zip(&b.mesh.face_of) {
        let Some(slot) = out.get_mut(*part as usize) else { continue };
        for &i in t {
            let p = b.mesh.positions[i as usize];
            let e = slot.get_or_insert([p, p]);
            e[0] = V3 { x: e[0].x.min(p.x), y: e[0].y.min(p.y), z: e[0].z.min(p.z) };
            e[1] = V3 { x: e[1].x.max(p.x), y: e[1].y.max(p.y), z: e[1].z.max(p.z) };
        }
    }
    out
}

/// `values` with `name` set to `v`.
pub fn with_value(values: &[(String, Value)], name: &str, v: f64) -> Vec<(String, Value)> {
    let mut out: Vec<_> = values.iter().filter(|(n, _)| n != name).cloned().collect();
    out.push((name.to_string(), Value::Num(v)));
    out
}

/// The shape with these type and instance values, at the coarse level used for probing and dragging.
pub fn shape(f: &Family, types: &[(String, Value)], inst: &[(String, Value)], lod: Lod) -> Result<Built, String> {
    let r = f.resolve(types, inst).map_err(|e| e.to_string())?;
    let (b, faults) = f.build_lenient_shown(&r, lod).map_err(|e| e.to_string())?;
    match faults.first() {
        Some(x) => Err(format!("{}: {}", x.name, x.msg)),
        None => Ok(b),
    }
}

/// Type or instance values with `name` changed, as the parameter's scope says.
pub fn changed(f: &Family, types: &[(String, Value)], inst: &[(String, Value)], name: &str, v: f64) -> (Vec<(String, Value)>, Vec<(String, Value)>) {
    if f.param(name).is_some_and(|p| p.instance) {
        (types.to_vec(), with_value(inst, name, v))
    } else {
        (with_value(types, name, v), inst.to_vec())
    }
}

/// The length parameters that move the visible shape, found by changing each a little and
/// looking at which side of which body moved: no per-category rule.
pub fn handles(f: &Family, types: &[(String, Value)], inst: &[(String, Value)]) -> Vec<Handle> {
    let free = f.params.iter().filter(|p| p.kind == Kind::Length && p.formula.is_none());
    // nothing to probe: not even the base shape is worth building
    if free.clone().next().is_none() {
        return vec![];
    }
    let Ok(r) = f.resolve(types, inst) else { return vec![] };
    let Ok(base) = shape(f, types, inst, Lod::Coarse) else { return vec![] };
    let was = boxes(&base);
    let mut out: Vec<Handle> = vec![];
    for p in free.take(MAX_PROBED) {
        if out.len() == MAX_HANDLES || crate::cancel::requested() {
            break;
        }
        let Some(v) = r.num(&p.name) else { continue };
        let d = (v.abs() * 0.1).max(0.01);
        // down when up is past a limit or does not build
        let probe = [d, -d].into_iter().find_map(|d| {
            let (t, i) = changed(f, types, inst, &p.name, v + d);
            shape(f, &t, &i, Lod::Coarse).ok().map(|b| (d, b))
        });
        let Some((d, now)) = probe else { continue };
        if now.parts.len() != was.len() {
            continue;
        }
        // (speed, part, axis, upper side)
        let mut best: Option<(f64, usize, usize, bool)> = None;
        for (k, (a, b)) in was.iter().zip(boxes(&now)).enumerate() {
            let (Some(a), Some(b)) = (a, b) else { continue };
            for axis in 0..3 {
                for side in [1usize, 0] {
                    let speed = (comp(b[side], axis) - comp(a[side], axis)) / d;
                    if speed.abs() > 0.05 && best.is_none_or(|x| speed.abs() > x.0.abs() + 1e-9) {
                        best = Some((speed, k, axis, side == 1));
                    }
                }
            }
        }
        let Some((speed, k, axis, upper)) = best else { continue };
        let Some(b) = was[k] else { continue };
        let mid = V3 { x: (b[0].x + b[1].x) / 2.0, y: (b[0].y + b[1].y) / 2.0, z: (b[0].z + b[1].z) / 2.0 };
        let at = |x: f64| match axis {
            0 => V3 { x, ..mid },
            1 => V3 { y: x, ..mid },
            _ => V3 { z: x, ..mid },
        };
        let (held, other) = if upper { (1, 0) } else { (0, 1) };
        out.push(Handle { param: p.name.clone(), value: v, axis, fixed: at(comp(b[other], axis)), moving: at(comp(b[held], axis)), speed });
    }
    out
}

/// The round step of the unit: 10 mm, or half an inch.
pub fn step_of(imperial: bool) -> f64 {
    if imperial {
        0.0127
    } else {
        0.01
    }
}

pub fn snap(v: f64, step: f64) -> f64 {
    if step > 0.0 {
        (v / step).round() * step
    } else {
        v
    }
}

/// `v` kept inside the parameter's limit, and above zero for a size (an offset may be signed).
pub fn settle(f: &Family, name: &str, v: f64) -> (f64, Option<Stop>) {
    let l = f.limits.iter().find(|l| l.param == name);
    if let Some(a) = l.and_then(|l| l.min).filter(|a| v < *a) {
        return (a, Some(Stop { bound: a, upper: false }));
    }
    if let Some(b) = l.and_then(|l| l.max).filter(|b| v > *b) {
        return (b, Some(Stop { bound: b, upper: true }));
    }
    let signed = f.param(name).is_some_and(|p| matches!(p.default, Value::Num(d) if d <= 0.0));
    (if signed { v } else { v.max(0.001) }, None)
}

/// Whether a running rebuild gives way to a newer value. Not once nothing new was shown for a
/// while: a heavy family dragged without pause would never be drawn.
pub fn gives_way(since_shown: Duration) -> bool {
    since_shown < Duration::from_millis(300)
}

/// What one rebuild is made from.
#[derive(Clone)]
pub struct Job {
    pub family: Arc<Family>,
    pub types: Vec<(String, Value)>,
    pub inst: Vec<(String, Value)>,
    pub lod: Lod,
}

/// A finished rebuild; an error is the rule or body that does not hold at these values.
pub struct Done {
    pub job: Job,
    pub built: Result<Built, String>,
    /// Arrows at these values; asked for with [`Live::ask_handles`].
    pub handles: Option<Vec<Handle>>,
}

fn work(job: Job, with_handles: bool) -> Done {
    let built = shape(&job.family, &job.types, &job.inst, job.lod);
    let handles = with_handles.then(|| handles(&job.family, &job.types, &job.inst));
    Done { job, built, handles }
}

#[cfg(not(target_arch = "wasm32"))]
mod run {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};

    #[derive(Default)]
    pub struct Runner {
        busy: Option<(crate::cancel::Token, Receiver<Option<Done>>)>,
    }

    impl Runner {
        pub fn busy(&self) -> bool {
            self.busy.is_some()
        }

        pub fn start(&mut self, job: Job, with_handles: bool) {
            let token = crate::cancel::Token::new();
            let (tx, rx) = channel();
            let t = token.clone();
            std::thread::spawn(move || {
                let done = crate::cancel::scope(&t, || work(job, with_handles));
                // a stopped build may be a part of one
                let _ = tx.send((!t.is_cancelled()).then_some(done));
            });
            self.busy = Some((token, rx));
        }

        pub fn stop(&mut self) {
            if let Some((t, _)) = &self.busy {
                t.cancel();
            }
        }

        /// `Some` once the running job ended; inside `None`: it was stopped.
        pub fn finished(&mut self) -> Option<Option<Done>> {
            use std::sync::mpsc::TryRecvError;
            let got = match self.busy.as_ref()?.1.try_recv() {
                Ok(d) => d,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => None,
            };
            self.busy = None;
            Some(got)
        }
    }
}

/// The browser has one thread: a job runs at the frame that asks for its result, so a frame
/// holds at most one rebuild and it is always the newest.
#[cfg(target_arch = "wasm32")]
mod run {
    use super::*;

    #[derive(Default)]
    pub struct Runner {
        busy: Option<(Job, bool)>,
    }

    impl Runner {
        pub fn busy(&self) -> bool {
            self.busy.is_some()
        }

        pub fn start(&mut self, job: Job, with_handles: bool) {
            self.busy = Some((job, with_handles));
        }

        pub fn stop(&mut self) {
            self.busy = None;
        }

        pub fn finished(&mut self) -> Option<Option<Done>> {
            self.busy.take().map(|(j, h)| Some(work(j, h)))
        }
    }
}

/// Rebuilds beside the window: the newest value waits, older ones are dropped.
#[derive(Default)]
pub struct Live {
    runner: run::Runner,
    next: Option<(Job, bool)>,
    shown: Option<Instant>,
    /// The running rebuild places the arrows: it is not stopped, they would stay at old values.
    placing: bool,
}

impl Live {
    pub fn ask(&mut self, job: Job) {
        self.put(job, false);
    }

    /// A rebuild that also places the arrows anew (after a release, not while dragging).
    pub fn ask_handles(&mut self, job: Job) {
        self.put(job, true);
    }

    fn put(&mut self, job: Job, with_handles: bool) {
        if !self.placing && self.shown.is_some_and(|t| gives_way(t.elapsed())) {
            self.runner.stop();
        }
        self.shown.get_or_insert_with(Instant::now);
        let wanted = self.next.take().is_some_and(|n| n.1);
        self.next = Some((job, with_handles || wanted));
    }

    pub fn busy(&self) -> bool {
        self.runner.busy() || self.next.is_some()
    }

    /// Call once a frame: the rebuild that ended since the last call, then the newest one starts.
    pub fn poll(&mut self) -> Option<Done> {
        let done = self.runner.finished().flatten();
        if done.is_some() {
            self.shown = Some(Instant::now());
        }
        if !self.runner.busy() {
            if let Some((job, h)) = self.next.take() {
                self.placing = h;
                self.runner.start(job, h);
            }
        }
        done
    }

    /// Forgets everything asked for.
    pub fn clear(&mut self) {
        self.runner = Default::default();
        self.next = None;
        self.shown = None;
        self.placing = false;
    }
}

#[cfg(test)]
#[path = "drag_tests.rs"]
mod tests;
