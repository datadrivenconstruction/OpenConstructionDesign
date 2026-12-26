// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Off-frame chunk vertex building: worker threads turn shared `Arc<SceneMesh>` into flat
//! vertices, the frame thread only uploads the finished data to the GPU within the budget. Every frame
//! takes back what has not started and queues it anew in its own order of visibility, so the threads stay
//! busy through a slow frame; stale results are dropped by the receiver using the fingerprint.

use crate::chunks::{crease_vertices, set_cat, tri_vertices, Inst};
use crate::scene::{SceneMesh, Vertex};
use crate::vpack::{bounds, pack_edges, pack_tris, Deq, Stream};
use glam::Vec3;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// Chunk mesh, category number and placement of a rare body (vertices are computed during the build,
/// there is no CPU copy of the mesh).
pub(crate) type MeshItem = (Arc<SceneMesh>, u8, Option<Inst>);
pub(crate) type MeshList = Arc<Vec<MeshItem>>;

/// Mesh edges keyed by content fingerprint: editing a neighbour rebuilds the chunk, but the edge dictionary
/// of unchanged bodies is not rebuilt. The oldest entries beyond the budget are evicted.
struct Creases {
    map: std::collections::HashMap<u64, Arc<Vec<Vertex>>>,
    order: VecDeque<u64>,
    bytes: usize,
}

const CREASE_BUDGET: usize = 96 << 20;
/// Below this size the edge dictionary is cheaper than a fingerprint and a cache entry.
const CREASE_CACHE_MIN_TRIS: usize = 24;

static CREASES: Mutex<Option<Creases>> = Mutex::new(None);

pub(crate) fn crease_cached(m: &SceneMesh, out: &mut Vec<Vertex>) {
    // a section fill has no edges of its own: its contour is in `Scene::cut_lines`
    if crate::style::is_cap(m.tag) {
        return;
    }
    if m.triangles.len() < CREASE_CACHE_MIN_TRIS {
        crease_vertices(m, out);
        return;
    }
    if crate::scene::is_foliage(m.tag) {
        return;
    }
    // geometry only: the same shape under another element shares the entry, the element is set on the way out
    let key = crate::feature_edges::shape_key(m);
    let hit = CREASES
        .lock()
        .ok()
        .and_then(|c| c.as_ref().and_then(|c| c.map.get(&key).cloned()));
    if let Some(v) = hit {
        out.extend(v.iter().map(|x| Vertex { element: m.element, ..*x }));
        return;
    }
    let mut v = Vec::new();
    crease_vertices(m, &mut v);
    out.extend_from_slice(&v);
    let size = v.len() * std::mem::size_of::<Vertex>() + 64;
    if size > CREASE_BUDGET / 4 {
        return;
    }
    let Ok(mut g) = CREASES.lock() else { return };
    let c = g.get_or_insert_with(|| Creases {
        map: Default::default(),
        order: VecDeque::new(),
        bytes: 0,
    });
    if c.map.insert(key, Arc::new(v)).is_none() {
        c.order.push_back(key);
        c.bytes += size;
    }
    while c.bytes > CREASE_BUDGET {
        let Some(k) = c.order.pop_front() else { break };
        if let Some(old) = c.map.remove(&k) {
            c.bytes -= old.len() * std::mem::size_of::<Vertex>() + 64;
        }
    }
}

pub(crate) fn item_element(m: &MeshItem) -> u32 {
    m.2.map_or(m.0.element, |i| i.element)
}

fn place_vertices(v: &mut [Vertex], i: &Inst) {
    for x in v {
        x.pos = i.m.transform_point3(Vec3::from(x.pos)).into();
        x.normal =
            i.m.transform_vector3(Vec3::from(x.normal))
                .normalize_or_zero()
                .into();
        x.element = i.element;
    }
}

/// Compressed chunk vertices from origin `deq`; for glass — triangle centres for sorting.
pub(crate) struct Built {
    pub deq: Deq,
    pub tri: Stream,
    pub lines: Stream,
    pub centers: Vec<Vec3>,
}

impl Built {
    pub fn bytes(&self) -> u64 {
        self.tri.bytes() + self.lines.bytes()
    }
}

/// `crease_limit` — a mesh with many triangles goes without crease edges (the background
/// build does not spend minutes on the edge dictionary of a single body).
/// `last` — the provoking vertex of a triangle is the last (GL).
pub(crate) fn build_meshes(
    list: &[MeshItem],
    glass: bool,
    crease_limit: usize,
    last: bool,
) -> Built {
    let tris: usize = list.iter().map(|m| m.0.triangles.len()).sum();
    let mut v = Vec::with_capacity(tris * 3);
    let mut l = vec![];
    for (m, cat, place) in list {
        let (v0, l0) = (v.len(), l.len());
        tri_vertices(m, &mut v);
        if m.triangles.len() <= crease_limit {
            crease_cached(m, &mut l);
        }
        if let Some(i) = place {
            place_vertices(&mut v[v0..], i);
            place_vertices(&mut l[l0..], i);
        }
        set_cat(&mut v[v0..], *cat);
        set_cat(&mut l[l0..], *cat);
    }
    let centers = if glass {
        v.chunks_exact(3)
            .map(|t: &[Vertex]| {
                (Vec3::from(t[0].pos) + Vec3::from(t[1].pos) + Vec3::from(t[2].pos)) / 3.0
            })
            .collect()
    } else {
        vec![]
    };
    let mut b = bounds(&v);
    b.union(&bounds(&l));
    let deq = Deq::of(&b);
    Built {
        deq,
        tri: pack_tris(&v, deq, glass, last),
        lines: pack_edges(&l, deq, &v),
        centers,
    }
}

/// Prototype mesh from the `deq` shared by its levels: edges — only on the exact level.
pub(crate) fn build_proto(
    m: &SceneMesh,
    cat: u8,
    lines: bool,
    deq: Deq,
    last: bool,
) -> (Stream, Stream) {
    let (mut v, mut l) = (vec![], vec![]);
    tri_vertices(m, &mut v);
    if lines {
        crease_cached(m, &mut l);
    }
    set_cat(&mut v, cat);
    set_cat(&mut l, cat);
    (pack_tris(&v, deq, false, last), pack_edges(&l, deq, &v).with_short(&l))
}

pub(crate) struct ProtoJob {
    /// Key of a prototype level in memory accounting.
    pub key: u64,
    pub mesh: Arc<SceneMesh>,
    pub cat: u8,
    pub lines: bool,
    pub deq: Deq,
    pub last: bool,
}

pub(crate) enum Job {
    Meshes {
        key: u64,
        stamp: u64,
        list: MeshList,
        glass: bool,
        crease_limit: usize,
        last: bool,
    },
    Protos(Vec<ProtoJob>),
}

pub(crate) enum Done {
    Meshes { key: u64, stamp: u64, built: Built },
    Protos(Vec<(u64, Stream, Stream)>),
}

impl Done {
    fn bytes(&self) -> u64 {
        match self {
            Done::Meshes { built, .. } => built.bytes(),
            Done::Protos(v) => v.iter().map(|x| x.1.bytes() + x.2.bytes()).sum(),
        }
    }
}

/// Tasks given out at once with threads: what they can finish during one slow frame.
const QUEUE_MAX: usize = 256;

/// Built data waiting for a frame, bytes: over it the threads start nothing new. What runs already
/// may end above it, one task a thread.
pub(crate) const BUILT_MAX: u64 = 2 << 20;

/// Frames that may pass over a waiting task before it is dropped: one for each other pane of a
/// split view, whose frame wants other pieces.
pub(crate) const PASSED_MAX: u8 = 3;

fn run(job: Job) -> Done {
    match job {
        Job::Meshes {
            key,
            stamp,
            list,
            glass,
            crease_limit,
            last,
        } => Done::Meshes {
            key,
            stamp,
            built: build_meshes(&list, glass, crease_limit, last),
        },
        Job::Protos(v) => Done::Protos(
            v.into_iter()
                .map(|j| {
                    let (a, b) = build_proto(&j.mesh, j.cat, j.lines, j.deq, j.last);
                    (j.key, a, b)
                })
                .collect(),
        ),
    }
}

#[derive(Default)]
struct Shared {
    /// With the number of frames that passed over the task.
    queue: Mutex<VecDeque<(Job, u8)>>,
    wake: Condvar,
    done: Mutex<Vec<Done>>,
    /// Bytes in `done`.
    built: AtomicU64,
    /// Tasks the threads ran.
    #[cfg(test)]
    runs: AtomicU64,
    stop: AtomicBool,
    /// Duration of the last task run in place, microseconds.
    last_us: AtomicU64,
}

/// Build time of one frame where there are no threads: half of a 60 Hz frame stays for drawing.
const INLINE_FRAME: web_time::Duration = web_time::Duration::from_millis(8);
/// Longest build time of one frame, for a view whose frames are slow (a software rasteriser).
const INLINE_MAX: web_time::Duration = web_time::Duration::from_millis(250);

/// Pieces without threads in the first frame of a build, however long they take: one alone costs a
/// whole slow frame to show.
const INLINE_FIRST: usize = 2;

/// A longer pause than this is no frame: a hidden tab or a view that was not drawn.
const INLINE_AWAY: web_time::Duration = web_time::Duration::from_secs(3);

/// Half of what the last frame took without its build, from `(time between pumps, build in it)`:
/// where drawing takes half a second, building 8 ms a frame only asks for more such frames.
pub(crate) fn inline_budget(last: Option<(web_time::Duration, web_time::Duration)>) -> web_time::Duration {
    last.map(|(interval, built)| interval.saturating_sub(built))
        .filter(|drawn| *drawn < INLINE_AWAY)
        .map_or(INLINE_FRAME, |drawn| (drawn / 2).clamp(INLINE_FRAME, INLINE_MAX))
}

/// The drawing time a build goes by, from what it kept and the last pause. The browser queues frames
/// ahead of the card, so a short pause says little: a long one counts on, losing an eighth a pump.
pub(crate) fn drawn_time(
    kept: web_time::Duration,
    interval: web_time::Duration,
    built: web_time::Duration,
) -> web_time::Duration {
    let drawn = interval.saturating_sub(built);
    let kept = kept - kept / 8;
    if drawn < INLINE_AWAY { drawn.max(kept) } else { kept }
}

/// Worker threads; stopped on `Drop`. Without threads (failed to start) tasks
/// run in place.
pub(crate) struct Workers {
    shared: Arc<Shared>,
    alive: usize,
    /// Joined on drop: a thread still running at process exit is torn down mid-flight.
    threads: Vec<std::thread::JoinHandle<()>>,
}

fn worker(s: Arc<Shared>) {
    loop {
        let job = {
            let Ok(mut q) = s.queue.lock() else {
                return;
            };
            loop {
                if s.stop.load(Ordering::Relaxed) {
                    return;
                }
                if s.built.load(Ordering::Relaxed) < BUILT_MAX {
                    if let Some((j, _)) = q.pop_front() {
                        break j;
                    }
                }
                q = match s.wake.wait(q) {
                    Ok(q) => q,
                    Err(_) => return,
                };
            }
        };
        let d = run(job);
        if let Ok(mut out) = s.done.lock() {
            s.built.fetch_add(d.bytes(), Ordering::Relaxed);
            #[cfg(test)]
            s.runs.fetch_add(1, Ordering::Relaxed);
            out.push(d);
        }
        crate::perf::wake();
    }
}

impl Workers {
    pub fn new() -> Self {
        let n = crate::chunks::worker_count();
        let shared = Arc::new(Shared::default());
        let mut threads = Vec::with_capacity(n);
        for i in 0..n {
            let s = shared.clone();
            let t = std::thread::Builder::new()
                .name(format!("ddc-chunks-{i}"))
                .spawn(move || worker(s));
            if let Ok(t) = t {
                threads.push(t);
            }
        }
        Self {
            shared,
            alive: threads.len(),
            threads,
        }
    }

    /// The browser's kind: no threads, a task runs inside `push`.
    #[cfg(test)]
    pub(crate) fn inline() -> Self {
        Self { shared: Arc::default(), alive: 0, threads: vec![] }
    }

    /// Threads that never get to a task: the queue stays as the frames leave it.
    #[cfg(test)]
    pub(crate) fn stalled() -> Self {
        Self { shared: Arc::default(), alive: 1, threads: vec![] }
    }

    /// Tasks in flight at once with threads.
    pub fn max_jobs(&self) -> usize {
        QUEUE_MAX
    }

    /// Whether one more task may go out. With threads up to `QUEUE_MAX` (the next frame puts those that
    /// have not started in its own order). Without (the browser) a task runs inside `push`: the frame takes them for
    /// one a frame (`INLINE_FIRST` in the `first` of a build), more while another as long as the
    /// last one still fits `budget`, and no more while built data waits for its upload.
    pub fn has_room(&self, jobs: usize, since: web_time::Instant, budget: web_time::Duration, waiting_upload: bool, first: bool) -> bool {
        if self.alive > 0 {
            jobs < self.max_jobs()
        } else {
            let last = web_time::Duration::from_micros(self.shared.last_us.load(Ordering::Relaxed));
            jobs < if first { INLINE_FIRST } else { 1 } || (!waiting_upload && since.elapsed() + last < budget)
        }
    }

    pub fn push(&self, job: Job) {
        self.push_passed(job, 0);
    }

    /// Takes back every task that has not started, in order.
    pub fn withdraw(&self) -> Vec<(Job, u8)> {
        self.shared.queue.lock().map(|mut q| q.drain(..).collect()).unwrap_or_default()
    }

    /// Queues a task that `passed` frames in a row did not ask for.
    pub fn push_passed(&self, job: Job, passed: u8) {
        if self.alive == 0 {
            let t = web_time::Instant::now();
            let d = run(job);
            self.shared.last_us.store(t.elapsed().as_micros() as u64, Ordering::Relaxed);
            if let Ok(mut out) = self.shared.done.lock() {
                out.push(d);
            }
            crate::perf::wake();
            return;
        }
        if let Ok(mut q) = self.shared.queue.lock() {
            q.push_back((job, passed));
            self.shared.wake.notify_one();
        }
    }

    pub fn take_done(&self) -> Vec<Done> {
        let done = self
            .shared
            .done
            .lock()
            .map(|mut d| {
                self.shared.built.store(0, Ordering::Relaxed);
                std::mem::take(&mut *d)
            })
            .unwrap_or_default();
        if !done.is_empty() {
            // under the queue lock: no thread falls asleep between its look at `built` and the wait
            let _guard = self.shared.queue.lock();
            self.shared.wake.notify_all();
        }
        done
    }

    /// Finished tasks no frame has taken yet, and their bytes.
    #[cfg(test)]
    pub(crate) fn built(&self) -> (usize, u64) {
        self.shared.done.lock().map_or((0, 0), |d| (d.len(), d.iter().map(Done::bytes).sum()))
    }

    #[cfg(test)]
    pub(crate) fn runs(&self) -> u64 {
        self.shared.runs.load(Ordering::Relaxed)
    }

    /// Keys of the chunks whose tasks have not started, in order.
    #[cfg(test)]
    pub(crate) fn queued(&self) -> Vec<u64> {
        let q = self.shared.queue.lock().unwrap();
        q.iter().filter_map(|(j, _)| if let Job::Meshes { key, .. } = j { Some(*key) } else { None }).collect()
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        {
            // the queue is held during notification: the thread cannot fall asleep between the check and the wait
            let _guard = self.shared.queue.lock();
            self.shared.wake.notify_all();
        }
        // a worker ends after its current job; the queue is not drained
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use web_time::{Duration, Instant};

    fn tri() -> Arc<SceneMesh> {
        Arc::new(SceneMesh {
            element: 1,
            tag: 0,
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            triangles: vec![[0, 1, 2]],
        })
    }

    /// The triangles of a section fill draw no lines: the contour comes from the scene.
    #[test]
    fn a_section_fill_has_no_triangle_edges() {
        let cap = SceneMesh {
            element: 3,
            tag: crate::style::cap_tag([9, 9, 9]),
            positions: vec![[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]],
            triangles: vec![[0, 1, 2]],
        };
        let mut v = vec![];
        crease_cached(&cap, &mut v);
        assert!(v.is_empty());
    }

    /// A second element of a cached shape gets the shape's edges as its own, not as the first one's.
    #[test]
    fn a_shared_shape_keeps_each_elements_edges() {
        let a = relief(8, 9_001);
        let b = SceneMesh { element: a.element + 1, tag: a.tag, positions: a.positions.clone(), triangles: a.triangles.clone() };
        assert!(a.triangles.len() >= CREASE_CACHE_MIN_TRIS);
        let (mut va, mut vb) = (vec![], vec![]);
        crease_cached(&a, &mut va);
        let stored = || CREASES.lock().unwrap().as_ref().and_then(|c| c.map.get(&crate::feature_edges::shape_key(&b)).cloned());
        assert!(stored().is_some(), "the second element finds the first one's list");
        crease_cached(&b, &mut vb);
        assert!(!va.is_empty() && va.len() == vb.len());
        assert!(va.iter().all(|v| v.element == a.element) && vb.iter().all(|v| v.element == b.element));
        assert!(va.iter().zip(&vb).all(|(x, y)| x.pos == y.pos));
    }

    /// Terrain of n×n quads: many creases, the fingerprint depends on `seed`.
    fn relief(n: u32, seed: u32) -> SceneMesh {
        let h = |x: u32, y: u32| (((x * 7 + y * 13 + seed) % 5) as f32) * 0.3;
        let positions = (0..=n)
            .flat_map(|y| (0..=n).map(move |x| [x as f32, y as f32, h(x, y)]))
            .collect();
        let at = |x: u32, y: u32| y * (n + 1) + x;
        let triangles = (0..n)
            .flat_map(|y| {
                (0..n).flat_map(move |x| {
                    [
                        [at(x, y), at(x + 1, y), at(x + 1, y + 1)],
                        [at(x, y), at(x + 1, y + 1), at(x, y + 1)],
                    ]
                })
            })
            .collect();
        SceneMesh {
            element: 5 + seed,
            tag: 0,
            positions,
            triangles,
        }
    }

    fn sorted(mut v: Vec<Vertex>) -> Vec<[u32; 8]> {
        let mut rows: Vec<[u32; 8]> = v
            .drain(..)
            .map(|x| {
                let p = x.pos.map(f32::to_bits);
                let n = x.normal.map(f32::to_bits);
                [p[0], p[1], p[2], n[0], n[1], n[2], x.element, x.tag]
            })
            .collect();
        rows.sort_unstable();
        rows
    }

    #[test]
    fn crease_cache_returns_the_same_edges_and_skips_the_rebuild() {
        let m = relief(120, 1);
        let mut want = vec![];
        let t0 = web_time::Instant::now();
        crease_vertices(&m, &mut want);
        let cold = t0.elapsed();
        assert!(want.len() > 1000);
        let mut first = vec![Vertex {
            pos: [9.0; 3],
            normal: [0.0; 3],
            element: 0,
            tag: 0,
        }];
        crease_cached(&m, &mut first);
        assert_eq!(first.len(), want.len() + 1, "appends after what is there");
        let t1 = web_time::Instant::now();
        let mut again = vec![];
        crease_cached(&m, &mut again);
        let warm = t1.elapsed();
        assert_eq!(sorted(again.clone()), sorted(want.clone()));
        assert_eq!(sorted(first[1..].to_vec()), sorted(want));
        // different content — a different key: its own edges and its own element number
        let other = relief(120, 2);
        let mut o = vec![];
        crease_cached(&other, &mut o);
        let mut o_want = vec![];
        crease_vertices(&other, &mut o_want);
        assert_eq!(sorted(o), sorted(o_want));
        eprintln!("creases 28.8k tris: built {cold:?}, cached {warm:?}");
    }

    #[test]
    fn crease_limit_only_drops_lines() {
        let list = vec![(tri(), 2u8, None)];
        let a = build_meshes(&list, true, usize::MAX, false);
        assert_eq!((a.tri.count(), a.tri.v.len()), (3, 3));
        assert_eq!(a.lines.count(), 6, "open triangle: three boundary edges");
        assert_eq!(a.lines.v.len(), 3, "edge ends are shared");
        assert_eq!(a.centers.len(), 1);
        assert!((0..a.tri.v.len() as u32).all(|k| (a.tri.at(k).tag >> 24) & 15 == 2));
        let b = build_meshes(&list, false, 0, false);
        assert_eq!(b.tri.count(), 3);
        assert!(b.lines.count() == 0 && b.centers.is_empty());
    }

    #[test]
    fn placed_item_is_moved_and_carries_its_element() {
        let i = Inst {
            m: glam::Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0))
                * glam::Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2),
            element: 77,
        };
        let b = build_meshes(&[(tri(), 0u8, Some(i))], false, usize::MAX, false);
        for st in [&b.tri, &b.lines] {
            assert!((0..st.v.len() as u32).all(|k| st.at(k).element == 77));
        }
        let at = |k: u32| {
            let v = b.tri.at(b.tri.vertex_of(k));
            (b.deq.pos(v.q), v.n)
        };
        let (p, _) = at(1);
        assert!((p - Vec3::new(10.0, 1.0, 0.0)).length() < 1e-5, "{p}");
        let n = crate::vpack::unoct(at(0).1);
        assert!((n - Vec3::Z).length() < 1e-4, "{n}");
        assert_eq!(item_element(&(tri(), 0u8, Some(i))), 77);
        assert_eq!(item_element(&(tri(), 0u8, None)), 1);
    }

    #[test]
    fn dropped_workers_have_ended_their_threads() {
        let w = Workers::new();
        let shared = w.shared.clone();
        w.push(Job::Protos(vec![ProtoJob {
            key: 1,
            mesh: tri(),
            cat: 0,
            lines: true,
            deq: Deq::UNIT,
            last: false,
        }]));
        drop(w);
        // every thread held a clone: only this one is left once they are joined
        assert_eq!(Arc::strong_count(&shared), 1);
    }

    #[test]
    fn a_slow_view_builds_more_pieces_a_frame() {
        let ms = web_time::Duration::from_millis;
        let none = ms(0);
        assert_eq!(inline_budget(None), INLINE_FRAME);
        assert_eq!(inline_budget(Some((ms(16), none))), INLINE_FRAME);
        assert_eq!(inline_budget(Some((ms(200), none))), ms(100));
        assert_eq!(inline_budget(Some((ms(700), ms(250)))), ms(225), "the last build is not drawing time");
        assert_eq!(inline_budget(Some((ms(2000), none))), INLINE_MAX);
        assert_eq!(inline_budget(Some((ms(60_000), none))), INLINE_FRAME, "back from a hidden tab");
        let (w, since) = (Workers::inline(), web_time::Instant::now() - ms(20));
        assert!(w.has_room(0, since, INLINE_FRAME, false, false), "one piece a frame, always");
        assert!(!w.has_room(1, since, INLINE_FRAME, false, false));
        assert!(w.has_room(1, since, INLINE_FRAME, false, true), "a build starts with two");
        assert!(!w.has_room(2, since, INLINE_FRAME, false, true));
        assert!(w.has_room(1, since, INLINE_MAX, false, false), "a slow view goes on");
        w.shared.last_us.store(300_000, Ordering::Relaxed);
        assert!(!w.has_room(1, since, INLINE_MAX, false, false), "the next piece would not fit");
        w.shared.last_us.store(0, Ordering::Relaxed);
        assert!(!w.has_room(1, since, INLINE_MAX, true, false), "built data waits for its upload");
    }

    #[test]
    fn a_long_pause_counts_for_the_following_pumps() {
        let ms = web_time::Duration::from_millis;
        let budget = |d| inline_budget(Some((d, ms(0))));
        assert_eq!(drawn_time(ms(0), ms(700), ms(250)), ms(450), "the last build is not drawing time");
        let mut kept = drawn_time(ms(0), ms(520), ms(0));
        kept = drawn_time(kept, ms(21), ms(0));
        assert!(budget(kept) >= ms(200), "frames queued ahead of the card: {kept:?}");
        assert_eq!(drawn_time(ms(0), ms(60_000), ms(0)), ms(0), "back from a hidden tab");
        for _ in 0..40 {
            kept = drawn_time(kept, ms(16), ms(0));
        }
        assert_eq!((kept, budget(kept)), (ms(16), INLINE_FRAME), "one hitch passes");
    }

    /// Threads go on through a slow frame, but what they built and no frame took stays bounded.
    #[test]
    fn threads_pause_on_a_full_shelf_and_go_on_when_it_is_taken() {
        const JOBS: u64 = 64;
        let (w, mesh) = (Workers::new(), Arc::new(relief(120, 3)));
        let list: MeshList = Arc::new(vec![(mesh, 0, None)]);
        let one = build_meshes(&list, false, 0, false).bytes();
        assert!(one * JOBS > BUILT_MAX * 3, "{one} bytes a task");
        for key in 0..JOBS {
            w.push(Job::Meshes { key, stamp: 1, list: list.clone(), glass: false, crease_limit: 0, last: false });
        }
        let most = BUILT_MAX + one * w.threads.len() as u64;
        assert!(most < one * JOBS, "too few tasks to pass the limit");
        // until the threads stand still: one task takes far less than the pause
        let (t, mut runs) = (Instant::now(), 0);
        while t.elapsed() < Duration::from_secs(120) {
            std::thread::sleep(Duration::from_secs(2));
            if std::mem::replace(&mut runs, w.runs()) == w.runs() && w.built().1 >= BUILT_MAX {
                break;
            }
        }
        let shelf = w.built().1;
        assert!((BUILT_MAX..=most).contains(&shelf), "{shelf} bytes on the shelf, {most} at most");
        let (t, mut got) = (Instant::now(), 0);
        while got < JOBS && t.elapsed() < Duration::from_secs(120) {
            got += w.take_done().len() as u64;
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got, JOBS);
    }

    #[test]
    fn workers_return_every_job() {
        let w = Workers::new();
        assert!(w.max_jobs() >= 2);
        for k in 0..16u64 {
            w.push(Job::Protos(vec![ProtoJob {
                key: k,
                mesh: tri(),
                cat: 0,
                lines: k % 2 == 0,
                deq: Deq::UNIT,
                last: false,
            }]));
        }
        let t = Instant::now();
        let mut got = vec![];
        while got.len() < 16 && t.elapsed() < Duration::from_secs(20) {
            for d in w.take_done() {
                if let Done::Protos(v) = d {
                    got.extend(v.into_iter().map(|x| (x.0, x.2.count())));
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        got.sort_unstable();
        assert_eq!(got.len(), 16);
        assert_eq!(got[1], (1, 0), "no lines were asked for");
        assert_eq!(got[2], (2, 6));
    }
}
