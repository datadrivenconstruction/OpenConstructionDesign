// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Mesh booleans of family bodies, kept by what goes into them. Each is worked out in the frame
//! of its own body on a fixed grid, so the copies of an array, a turn or a mirror, the levels of
//! detail, the types and the trial values that leave a body as it was share one result, and that
//! result does not depend on what was built before.

use super::{bounds, welded, Mb, Tf};
use crate::csg::BoolOp;
use crate::mesh::Mesh;
use crate::V3;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

/// Steps of the grid in a metre, 2^36: 15 pm is finer than any tolerance of the booleans and far
/// coarser than the rounding of a moved or turned copy.
const GRID: f64 = 68_719_476_736.0;
/// Memory the kept results may take.
const KEPT_BYTES: usize = if cfg!(target_arch = "wasm32") { 16 << 20 } else { 64 << 20 };

/// One boolean result; `None`: the parts refuse it, with the reason.
pub(super) struct Kept {
    pub mesh: Result<Mesh, String>,
    /// Volume the tools took off the body.
    pub taken: f64,
    /// Operand triangles spent on it.
    pub work: usize,
    /// Stop checks made on the way; taking the result makes them again (`cancel::passed`).
    pub checks: u64,
}

#[derive(Default)]
struct Store {
    by: HashMap<u128, Arc<Kept>>,
    order: VecDeque<(u128, usize)>,
    bytes: usize,
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);

thread_local! {
    static MADE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Mesh booleans this thread worked out for families, not taken from the kept ones.
pub fn booleans_made() -> u64 {
    MADE.with(|m| m.get())
}

pub(super) fn count_one() {
    MADE.with(|m| m.set(m.get() + 1));
}

/// `m` in the frame `back` leads to, on the grid.
pub(super) fn local(m: &Mb, back: &Tf) -> Mb {
    let on = |x: f64| (x * GRID).round() / GRID + 0.0;
    let mut out = Mb {
        pos: m.pos.iter().map(|p| back.p3(*p)).map(|q| V3 { x: on(q.x), y: on(q.y), z: on(q.z) }).collect(),
        tris: m.tris.clone(),
    };
    if back.mirrored() {
        out.flip();
    }
    out
}

/// What a boolean is worked out from, and by which routine (`of`): a group's subtraction keeps
/// no `taken` or `work`, so a void's cut of the same bodies must not take its result.
pub(super) fn key<'a>(of: &'static str, op: BoolOp, groups: impl Iterator<Item = &'a [Mb]> + Clone) -> u128 {
    let half = |salt: u64| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (salt, of, std::mem::discriminant(&op), crate::csg2::LEGALIZE.with(|l| l.get())).hash(&mut h);
        for g in groups.clone() {
            g.len().hash(&mut h);
            for m in g {
                m.pos.len().hash(&mut h);
                m.pos.iter().for_each(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()].hash(&mut h));
                m.tris.hash(&mut h);
            }
        }
        h.finish()
    };
    (half(1) as u128) << 64 | half(2) as u128
}

fn store<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    f(STORE.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_with(Store::default))
}

/// The kept result of `k`, else the one `make` gives, kept from now on. `None` from `make` (a
/// stop, or no work left) is not kept.
pub(super) fn get(k: u128, make: impl FnOnce() -> Option<Kept>) -> Option<Arc<Kept>> {
    if let Some(x) = store(|s| s.by.get(&k).cloned()) {
        return (!crate::cancel::passed(x.checks)).then_some(x);
    }
    keep(k, make)
}

/// Works out the result of `k` and keeps it; `None` as in [`get`].
fn keep(k: u128, make: impl FnOnce() -> Option<Kept>) -> Option<Arc<Kept>> {
    let from = crate::cancel::checks();
    let mut made = make()?;
    if crate::cancel::requested() {
        return None;
    }
    made.checks = crate::cancel::checks().saturating_sub(from);
    let made = Arc::new(made);
    let size = 128 + made.mesh.as_ref().map_or(0, |m| m.positions.len() * 24 + m.triangles.len() * 16);
    store(|s| {
        if s.by.insert(k, made.clone()).is_none() {
            s.order.push_back((k, size));
            s.bytes += size;
        }
        while s.bytes > KEPT_BYTES {
            let Some((old, size)) = s.order.pop_front() else { break };
            s.by.remove(&old);
            s.bytes -= size;
        }
    });
    Some(made)
}

/// Works out on spare threads those of `jobs` that are not kept yet, for the build that follows
/// to take. The caller only waits, so its own stop checks count as when it takes a kept result.
pub(super) fn warm<J: Sync>(jobs: &[(u128, J)], make: impl Fn(&J) -> Option<Kept> + Sync) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let todo: Vec<&(u128, J)> = store(|s| jobs.iter().filter(|j| !s.by.contains_key(&j.0)).collect());
        // the key holds this thread's setting, which a new thread does not have
        if todo.len() < 2 || !crate::csg2::LEGALIZE.with(|l| l.get()) {
            return;
        }
        let lease = crate::pool::take(todo.len() - 1);
        if lease.count() == 0 {
            return;
        }
        let token = crate::cancel::current();
        let (next, done) = (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicU64::new(0));
        let work = || {
            use std::sync::atomic::Ordering::Relaxed;
            while let Some(j) = todo.get(next.fetch_add(1, Relaxed)) {
                if keep(j.0, || make(&j.1)).is_some() {
                    done.fetch_add(1, Relaxed);
                }
            }
        };
        std::thread::scope(|s| {
            let hs: Vec<_> = (0..=lease.count()).map(|_| s.spawn(|| crate::cancel::adopt(token.as_ref(), work))).collect();
            // a worker's panic reaches the caller with its own message
            for h in hs {
                h.join().unwrap_or_else(|p| std::panic::resume_unwind(p));
            }
        });
        MADE.with(|m| m.set(m.get() + done.into_inner()));
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (jobs, make);
    }
}

/// Work of one build on its voids; a boolean met again in the build costs nothing more.
#[derive(Clone, Default)]
pub(super) struct Work {
    spent: usize,
    seen: HashSet<u128>,
}

impl Work {
    /// Work left for the boolean `k`; `None` when it was paid for already.
    pub fn left(&self, k: u128, max: usize) -> Option<usize> {
        (!self.seen.contains(&k)).then(|| max.saturating_sub(self.spent))
    }
    /// Pays for `k`; false past `max`, and from then on.
    pub fn pay(&mut self, k: u128, work: usize, max: usize) -> bool {
        if self.seen.contains(&k) {
            return true;
        }
        self.spent = self.spent.saturating_add(work);
        if self.spent > max {
            self.spent = usize::MAX;
            return false;
        }
        self.seen.insert(k);
        true
    }
}

/// Members whose boxes meet or touch, straight or through others, in the order of their first
/// member; each boolean of such a cluster stands on its own.
pub(super) fn clusters(boxes: &[[V3; 2]]) -> Vec<Vec<usize>> {
    const TOUCH: f64 = 1e-6;
    fn root(g: &mut [usize], mut i: usize) -> usize {
        while g[i] != i {
            g[i] = g[g[i]];
            i = g[i];
        }
        i
    }
    let mut group: Vec<usize> = (0..boxes.len()).collect();
    let mut by_x: Vec<usize> = (0..boxes.len()).collect();
    by_x.sort_by(|a, b| boxes[*a][0].x.total_cmp(&boxes[*b][0].x));
    for (n, &i) in by_x.iter().enumerate() {
        for &j in &by_x[n + 1..] {
            let (a, b) = (&boxes[i], &boxes[j]);
            if b[0].x > a[1].x + TOUCH {
                break;
            }
            let meet = a[0].y <= b[1].y + TOUCH && b[0].y <= a[1].y + TOUCH && a[0].z <= b[1].z + TOUCH && b[0].z <= a[1].z + TOUCH;
            if meet {
                let (x, y) = (root(&mut group, i), root(&mut group, j));
                group[x.max(y)] = x.min(y);
            }
        }
    }
    let mut out: Vec<Vec<usize>> = vec![];
    let mut at: HashMap<usize, usize> = HashMap::new();
    for i in 0..boxes.len() {
        let r = root(&mut group, i);
        let k = *at.entry(r).or_insert_with(|| {
            out.push(vec![]);
            out.len() - 1
        });
        out[k].push(i);
    }
    out
}

/// `acc op` every body of `ms`; bodies whose boxes are apart go in one boolean. `after`: `acc`
/// is already the result of a boolean of checked bodies.
pub(super) fn fold(acc: Mesh, ms: &[Mb], op: BoolOp, mut after: bool) -> Result<Mesh, String> {
    let mut batches: Vec<Vec<(&Mb, [V3; 2])>> = vec![];
    for m in ms {
        let b = bounds(m);
        match batches.iter_mut().find(|bt| bt.iter().all(|o| super::apart(&o.1, &b))) {
            Some(bt) => bt.push((m, b)),
            None => batches.push(vec![(m, b)]),
        }
    }
    let mut cur = acc;
    for bt in batches {
        let tool = welded(&bt.iter().map(|x| x.0).collect::<Vec<_>>());
        cur = crate::csg2::mesh_boolean_after(&cur, &tool, op, crate::Tol::default(), after).map_err(|e| e.to_string())?.mesh;
        after = true;
    }
    Ok(cur)
}
