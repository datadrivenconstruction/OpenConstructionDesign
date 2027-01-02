// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Point clouds in the editor: the `mgr.pointcloud` window (add, progress, cancel, placement,
//! color mode, size, budget) and the points each 3D frame draws. The points stay in their files;
//! only references live here, saved with the project (`pointcloud_store.rs`). The 3D view asks
//! [`frame_for`] every frame; it reselects octree nodes only when the camera, the section box or
//! a setting changed enough to matter.

use crate::off_why::Why as _;
use std::sync::{Arc, Mutex};

use ddc_io::pointcloud::{Aabb, Cloud, ColorMode, Format, Octree, PointCloudRef};
use ddc_render::points::{PointFrame, PointVertex};

use crate::jobs::{Job, Poll};
use crate::shell::EditorApp;

#[path = "pointcloud_store.rs"]
mod store;
pub use store::frame as store_frame;
pub(crate) use store::project_changed;

/// Points one octree node keeps (one GPU-friendly batch).
pub const NODE_CAP: usize = 65_536;
/// Points drawn per frame at most, all clouds together.
pub const DEFAULT_BUDGET: usize = 2_000_000;
/// Survey coordinates further than this from the origin are shifted on import (f32 precision).
const FAR_M: f64 = 10_000.0;

/// A loaded cloud: points, octree and height range for the height colors.
pub struct Data {
    pub cloud: Cloud,
    pub tree: Octree,
    z: (f32, f32),
}

impl Data {
    pub fn new(cloud: Cloud) -> Self {
        let tree = Octree::build(&cloud.pos, NODE_CAP);
        let z = cloud.bounds().map_or((0.0, 1.0), |b| (b.min[2], b.max[2]));
        Self { cloud, tree, z }
    }
}

#[derive(Clone)]
pub struct Entry {
    pub r: PointCloudRef,
    pub data: Arc<Data>,
}

#[derive(Default)]
struct Shared {
    clouds: Vec<Entry>,
    budget: usize,
    /// Bumped by every change that alters the drawn points.
    rev: u64,
    cache: Option<(Key, PointFrame)>,
    frames: u64,
    /// Deviation colors from the last measurement; drawn instead of the color mode.
    heat: Option<Arc<Heat>>,
    /// Plan views show the level's slice of the clouds.
    slice_off: bool,
    /// The clouds before each change the assistant made, oldest first (`ai_undo`, `ai_reset`).
    ai_before: Vec<Before>,
    /// Project z of the 3D scene's zero: the current level's elevation.
    z0: f64,
    /// Project x, y of the scene's zero.
    xy0: [f64; 2],
    /// Model (`Editor::project_id`) the clouds belong to.
    bound: Option<u64>,
    /// References as the model stores them (sorted JSON); `None` before the first bind.
    written: Option<Vec<String>>,
    /// The model's write count and its stored list when last compared (undo and redo).
    seen: (u64, u64),
    stored: Option<String>,
    /// Stored references whose file is not read (being read, missing or unreadable): kept
    /// and saved with the project until the user removes them.
    missing: Vec<PointCloudRef>,
    /// Clouds of the model swapped out last, for one swap only: an assistant's empty sandbox
    /// and back does not read the scans again.
    parked: Vec<Entry>,
    /// Project file of the bound model (`None`: untitled or an assistant's copy).
    at: Option<std::path::PathBuf>,
}

/// What an assistant's cloud tool may change: placement, colors, visibility, deviation, slice.
#[derive(Clone)]
struct Before {
    refs: Vec<PointCloudRef>,
    heat: Option<Arc<Heat>>,
    slice_off: bool,
}

/// Distances of cloud points to model elements (`pointcloud_fit::measure`).
pub struct Heat {
    /// Per cloud: distance of every point, NaN where not measured.
    pub per: Vec<(Arc<Data>, Arc<Vec<f32>>)>,
    pub tol: f32,
    /// Distance drawn fully red; also the reach of the measurement.
    pub max: f32,
    pub stats: ddc_io::pointcloud::analysis::DevStats,
    /// Model elements measured against.
    pub elements: usize,
}

impl Heat {
    fn of(&self, d: &Arc<Data>) -> Option<&[f32]> {
        self.per
            .iter()
            .find(|(k, _)| Arc::ptr_eq(k, d))
            .map(|(_, v)| v.as_slice())
    }
}

/// Bumped by every change of the clouds or their placement (caches key on it).
pub fn rev() -> u64 {
    with(|s| s.rev)
}

pub fn heat() -> Option<Arc<Heat>> {
    with(|s| s.heat.clone())
}

/// Shows deviation colors, or brings back each cloud's own color mode (`None`).
pub fn set_heat(h: Option<Heat>) {
    with(|s| {
        s.heat = h.map(Arc::new);
        s.rev = next_rev();
    });
}

pub fn slice_on() -> bool {
    with(|s| !s.slice_off)
}

pub fn set_slice_on(on: bool) {
    with(|s| s.slice_off = !on);
}

/// Kept before an assistant's cloud tool changes anything; Undo and Reset view bring it back.
pub fn ai_mark() {
    with(|s| {
        let b = Before {
            refs: s.clouds.iter().map(|e| e.r.clone()).collect(),
            heat: s.heat.clone(),
            slice_off: s.slice_off,
        };
        s.ai_before.push(b);
    });
}

/// The assistant changed the clouds and Undo or Reset view would bring something back.
pub fn ai_changed() -> bool {
    with(|s| !s.ai_before.is_empty())
}

fn restore(s: &mut Shared, b: Before) {
    // clouds added or removed since keep their own state; the rest go back by file
    for (i, e) in s.clouds.iter_mut().enumerate() {
        if let Some(r) = b.refs.get(i).filter(|r| r.path == e.r.path) {
            e.r = r.clone();
        }
    }
    s.heat = b.heat;
    s.slice_off = b.slice_off;
    s.rev = next_rev();
}

/// Takes back the assistant's last cloud change; false when there was none.
pub fn ai_undo() -> bool {
    with(|s| match s.ai_before.pop() {
        Some(b) => {
            restore(s, b);
            true
        }
        None => false,
    })
}

/// Reset view: the clouds as they were before the assistant's first change.
pub fn ai_reset() -> bool {
    with(|s| {
        if s.ai_before.is_empty() {
            return false;
        }
        let first = s.ai_before.swap_remove(0);
        s.ai_before.clear();
        restore(s, first);
        true
    })
}

/// Another project: the kept states belong to the old one.
pub fn ai_forget() {
    with(|s| s.ai_before.clear());
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    rev: u64,
    eye: [f32; 3],
    clip: Option<([f32; 3], [f32; 3])>,
    z0: u64,
    xy0: [u64; 2],
}

#[cfg(not(test))]
static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

// unit tests run in parallel threads: each keeps its own clouds, so a test's scan never shows
// up as snap points in another test's 3D view
#[cfg(test)]
thread_local! {
    static SHARED: std::cell::RefCell<Option<Shared>> = const { std::cell::RefCell::new(None) };
}

/// Tests that touch the shared cloud list take this first: one at a time.
#[cfg(test)]
pub static TEST_LOCK: Mutex<()> = Mutex::new(());

/// Revisions are unique across threads, so caches keyed by them never mix two cloud lists.
fn next_rev() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn init() -> Shared {
    Shared {
        budget: DEFAULT_BUDGET,
        ..Default::default()
    }
}

#[cfg(not(test))]
fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    let mut g = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(init))
}

#[cfg(test)]
fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    SHARED.with(|c| f(c.borrow_mut().get_or_insert_with(init)))
}

/// Clouds keep project z; the 3D scene is built from the current level (z 0 at its elevation).
/// The 3D view sets this every frame from the editor's elevation.
pub fn set_scene_z0(z: f64) {
    with(|s| s.z0 = z);
}

pub fn scene_z0() -> f64 {
    with(|s| s.z0)
}

/// The plan position of the 3D scene's zero, set with [`set_scene_z0`].
pub fn set_scene_xy(o: [f64; 2]) {
    with(|s| s.xy0 = o);
}

fn scene_zero() -> [f64; 3] {
    with(|s| [s.xy0[0], s.xy0[1], s.z0])
}

/// A point of the 3D scene in project coordinates.
pub fn scene_to_abs(p: [f64; 3]) -> [f64; 3] {
    let o = scene_zero();
    std::array::from_fn(|k| p[k] + o[k])
}

/// A project point in the 3D scene's coordinates.
pub fn abs_to_scene(p: [f64; 3]) -> [f64; 3] {
    let o = scene_zero();
    std::array::from_fn(|k| p[k] - o[k])
}

/// The referenced clouds.
pub fn clouds() -> Vec<Entry> {
    with(|s| s.clouds.clone())
}

pub fn add(e: Entry) {
    with(|s| {
        s.clouds.push(e);
        s.rev = next_rev();
    });
}

pub fn remove(i: usize) {
    with(|s| {
        if i < s.clouds.len() {
            s.clouds.remove(i);
            s.rev = next_rev();
        }
    });
}

/// Stored references whose file is not read (see `Shared::missing`).
pub fn missing() -> Vec<PointCloudRef> {
    with(|s| s.missing.clone())
}

pub fn remove_missing(i: usize) {
    with(|s| {
        if i < s.missing.len() {
            s.missing.remove(i);
        }
    });
}

/// Points missing cloud `i` to `file`; its name, place and look stay. The other missing clouds of
/// the same folder follow when their files lie beside it. The files are read again.
fn relocate(a: &mut EditorApp, i: usize, file: &std::path::Path) {
    with(|s| {
        let Some(was) = s.missing.get(i).map(|r| std::path::PathBuf::from(&r.path)) else { return };
        for (k, r) in s.missing.iter_mut().enumerate() {
            let old = std::path::PathBuf::from(&r.path);
            if k == i {
                r.path = file.to_string_lossy().into_owned();
            } else if old.parent() == was.parent() && !old.is_file() {
                let near = old.file_name().map(|n| file.with_file_name(n)).filter(|p| p.is_file());
                if let Some(p) = near {
                    r.path = p.to_string_lossy().into_owned();
                }
            }
        }
        s.rev = next_rev();
    });
    a.pointcloud.msg = None;
    store::read(a, missing());
}

/// Changes the reference of cloud `i` (placement, color, size, visibility).
pub fn set_ref(i: usize, mut r: PointCloudRef) {
    with(|s| {
        if let Some(e) = s.clouds.get_mut(i) {
            if e.r != r {
                hand_pivot(&e.r, &mut r, e.data.cloud.origin);
                e.r = r;
                s.rev = next_rev();
            }
        }
    });
}

/// A survey cloud first moved by hand (window or assistant) turns about the file point the move
/// brought to the project origin, as one shifted on import does, not about the far file origin.
fn hand_pivot(old: &PointCloudRef, r: &mut PointCloudRef, origin: [f64; 3]) {
    let far = origin[0].abs() >= FAR_M || origin[1].abs() >= FAR_M;
    let unset = old.pivot == [0.0; 3] && r.pivot == [0.0; 3] && old.rotation_deg == 0.0;
    if far && unset && r.offset != old.offset {
        r.pivot = [-r.offset[0], -r.offset[1], 0.0];
    }
}

pub fn budget() -> usize {
    with(|s| s.budget)
}

pub fn set_budget(n: usize) {
    with(|s| {
        let n = n.clamp(100_000, 50_000_000);
        if s.budget != n {
            s.budget = n;
            s.rev = next_rev();
        }
    });
}

/// Cloud-local position of a project point (inverse of `PointCloudRef::place`, minus the origin).
fn to_local(r: &PointCloudRef, origin: [f64; 3], p: [f64; 3]) -> [f32; 3] {
    to_local64(r, origin, p).map(|v| v as f32)
}

fn to_local64(r: &PointCloudRef, origin: [f64; 3], p: [f64; 3]) -> [f64; 3] {
    let (s, c) = r.rotation_deg.to_radians().sin_cos();
    let (x, y) = (p[0] - r.offset[0] - r.pivot[0], p[1] - r.offset[1] - r.pivot[1]);
    [
        x * c + y * s + r.pivot[0] - origin[0],
        -x * s + y * c + r.pivot[1] - origin[1],
        p[2] - r.offset[2] - origin[2],
    ]
}

/// Cloud-local direction of a project direction (the rotation only).
fn dir_local(r: &PointCloudRef, d: [f64; 3]) -> [f64; 3] {
    let (s, c) = r.rotation_deg.to_radians().sin_cos();
    [d[0] * c + d[1] * s, -d[0] * s + d[1] * c, d[2]]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Entry and exit of the ray `o + t·d` (t ≥ 0) through box `b` grown by `pad`.
fn ray_box(o: [f64; 3], d: [f64; 3], b: &Aabb, pad: f64) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (0.0f64, f64::INFINITY);
    for k in 0..3 {
        let (lo, hi) = (f64::from(b.min[k]) - pad, f64::from(b.max[k]) + pad);
        if d[k].abs() < 1e-12 {
            if o[k] < lo || o[k] > hi {
                return None;
            }
            continue;
        }
        let (a, z) = ((lo - o[k]) / d[k], (hi - o[k]) / d[k]);
        t0 = t0.max(a.min(z));
        t1 = t1.min(a.max(z));
        if t0 > t1 {
            return None;
        }
    }
    Some((t0, t1))
}

/// Points one cursor pick tests at most (a few milliseconds).
const PICK_MAX: usize = 4_000_000;

/// The scan point nearest the eye among those within `a + b·t` of the ray `o + t·d` (project
/// coordinates, not the 3D scene's; metres, `d` of unit length; the reach grows with depth like a pixel does). `keep` drops
/// points (outside the section box, behind the model). Nodes are visited nearest first.
pub fn ray_pick(
    o: [f64; 3],
    d: [f64; 3],
    (a, b): (f64, f64),
    keep: &dyn Fn([f64; 3]) -> bool,
) -> Option<[f64; 3]> {
    use std::cmp::Reverse;
    let mut best: Option<(f64, [f64; 3])> = None;
    let mut tested = 0usize;
    for e in clouds().iter().filter(|e| e.r.visible) {
        let (r, data) = (&e.r, &e.data);
        let (tree, pts) = (&data.tree, &data.cloud.pos);
        let lo = to_local64(r, data.cloud.origin, o);
        let dl = dir_local(r, d);
        let enter = |n: &ddc_io::pointcloud::octree::Node| {
            let bx = &n.bounds;
            let half: f64 = (0..3)
                .map(|k| (f64::from(bx.max[k] - bx.min[k]) * 0.5).powi(2))
                .sum::<f64>()
                .sqrt();
            let c: Vec<f64> = (0..3).map(|k| f64::from(bx.min[k] + bx.max[k]) * 0.5 - lo[k]).collect();
            let far = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt() + half;
            ray_box(lo, dl, bx, a + b * far).map(|t| t.0)
        };
        let mut heap = std::collections::BinaryHeap::new();
        if let Some(t) = tree.nodes.first().and_then(enter) {
            heap.push(Reverse((t.to_bits(), 0u32)));
        }
        while let Some(Reverse((tb, n))) = heap.pop() {
            if best.is_some_and(|x| x.0 < f64::from_bits(tb)) || tested > PICK_MAX {
                break;
            }
            let node = &tree.nodes[n as usize];
            let (s0, s1) = (node.start as usize, (node.start + node.len) as usize);
            for &k in &tree.order[s0..s1] {
                tested += 1;
                let q = pts[k as usize];
                let v = [
                    f64::from(q[0]) - lo[0],
                    f64::from(q[1]) - lo[1],
                    f64::from(q[2]) - lo[2],
                ];
                let t = dot3(v, dl);
                if t <= 0.0 || best.is_some_and(|x| x.0 <= t) {
                    continue;
                }
                let reach = a + b * t;
                if dot3(v, v) - t * t > reach * reach {
                    continue;
                }
                let w = r.place(data.cloud.world(k as usize));
                if keep(w) {
                    best = Some((t, w));
                }
            }
            for &c in &node.children {
                if let Some(t) = enter(&tree.nodes[c as usize]) {
                    heap.push(Reverse((t.to_bits(), c)));
                }
            }
        }
    }
    best.map(|x| x.1)
}

/// Scan points of the visible clouds within `rad` of `p` (project metres), at most `max`;
/// coarse nodes come first, so a cut list is still an even sample.
pub fn around(p: [f64; 3], rad: f64, max: usize) -> Vec<[f64; 3]> {
    let mut out = vec![];
    for e in clouds().iter().filter(|e| e.r.visible) {
        let (r, data) = (&e.r, &e.data);
        let c = to_local64(r, data.cloud.origin, p);
        let bx = Aabb {
            min: [(c[0] - rad) as f32, (c[1] - rad) as f32, (c[2] - rad) as f32],
            max: [(c[0] + rad) as f32, (c[1] + rad) as f32, (c[2] + rad) as f32],
        };
        let tree = &data.tree;
        let mut queue: std::collections::VecDeque<u32> =
            (!tree.nodes.is_empty()).then_some(0).into_iter().collect();
        while let Some(n) = queue.pop_front() {
            let node = &tree.nodes[n as usize];
            if !node.bounds.intersects(&bx) {
                continue;
            }
            let (s0, s1) = (node.start as usize, (node.start + node.len) as usize);
            for &k in &tree.order[s0..s1] {
                let q = data.cloud.pos[k as usize];
                let v = [
                    f64::from(q[0]) - c[0],
                    f64::from(q[1]) - c[1],
                    f64::from(q[2]) - c[2],
                ];
                if dot3(v, v) <= rad * rad {
                    out.push(r.place(data.cloud.world(k as usize)));
                    if out.len() >= max {
                        return out;
                    }
                }
            }
            queue.extend(node.children.iter().copied());
        }
    }
    out
}

/// Scan points a face is fitted through, and how far they may spread from it, metres.
const FACE_PTS: usize = 1500;
pub const FACE_FLAT: f64 = 0.015;

/// The plane of the scan around `p` (radius `rad`), when the points there lie on one face.
pub fn face_at(p: [f64; 3], rad: f64) -> Option<ddc_io::pointcloud::analysis::Plane> {
    let pts = around(p, rad, FACE_PTS);
    ddc_io::pointcloud::analysis::fit_plane(&pts).filter(|f| f.count >= 12 && f.rms <= FACE_FLAT)
}

/// Height gap that parts two scanned layers, metres: the two faces of a slab are further apart,
/// the rows of a wall scanned every 5 cm and a sloped floor are closer.
const LAYER_GAP: f64 = 0.1;

/// The points of `pts` in the layer through height `z`: the run of heights around `z` with no
/// gap over [`LAYER_GAP`].
fn layer_of(mut pts: Vec<[f64; 3]>, z: f64) -> Vec<[f64; 3]> {
    pts.sort_by(|a, b| a[2].total_cmp(&b[2]));
    let Some(at) = pts.iter().position(|q| q[2] >= z - 1e-9) else {
        return pts;
    };
    let (mut lo, mut hi) = (at, at);
    while lo > 0 && pts[lo][2] - pts[lo - 1][2] <= LAYER_GAP {
        lo -= 1;
    }
    while hi + 1 < pts.len() && pts[hi + 1][2] - pts[hi][2] <= LAYER_GAP {
        hi += 1;
    }
    pts.truncate(hi + 1);
    pts.drain(..lo);
    pts
}

// per window thread: a project swap elsewhere in the process must not disarm it
thread_local!(static FLOOR_PICK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// A click in 3D makes a level at the scan floor under it (armed from the window).
pub fn floor_pick() -> bool {
    FLOOR_PICK.get()
}

pub fn set_floor_pick(on: bool) {
    FLOOR_PICK.set(on);
}

/// Height of the scan floor under the ray: the level plane fitted around the point it meets.
/// The error is a catalog key.
pub fn floor_at(o: [f64; 3], d: [f64; 3], reach: (f64, f64)) -> Result<f64, &'static str> {
    let p = ray_pick(o, d, reach, &|_| true).ok_or("pointcloud.pick_none")?;
    // a slab scanned from both sides (ceiling 2.8, floor above 3.0): fit the clicked layer only
    let pts = layer_of(around(p, 0.3, FACE_PTS), p[2]);
    // one row of points (the top of a wall) fits a level plane too: a floor spreads both ways
    let span = |k: usize| {
        let v = pts.iter().map(|q| q[k]);
        v.clone().fold(f64::NEG_INFINITY, f64::max) - v.fold(f64::INFINITY, f64::min)
    };
    let f = ddc_io::pointcloud::analysis::fit_plane(&pts)
        .filter(|f| f.count >= 12 && f.rms <= FACE_FLAT && f.is_horizontal(10.0))
        .filter(|_| span(0) >= 0.1 && span(1) >= 0.1)
        .ok_or("pointcloud.pick_not_floor")?;
    Ok((f.project(p)[2] * 1000.0).round() / 1000.0)
}

/// After the 3D view's frame: with the floor pick armed, a click makes a level at the scan
/// floor under it and is not a selection click.
pub fn after_show_3d(
    ed: &mut crate::editor::Editor,
    view: &crate::viewport::Viewport,
    clicked: Option<Option<u32>>,
) -> Option<Option<u32>> {
    if clicked.is_none() || !floor_pick() {
        return clicked;
    }
    let Some((o, d)) = view.click_ray else {
        return clicked;
    };
    set_floor_pick(false);
    let o = scene_to_abs(o.map(f64::from));
    let d = d.map(f64::from);
    let l = dot3(d, d).sqrt().max(1e-12);
    let d = d.map(|v| v / l);
    // a few pixels at any depth: 1 cm at the eye, 6 mm more per metre
    ed.status = Some(match floor_at(o, d, (0.01, 0.006)) {
        Ok(z) => {
            let name = ed.next_level_name(z);
            match ed.try_add_level(&name, z) {
                Ok(_) => crate::tr("pointcloud.level_made", &[("name", &name)]),
                Err(e) => e,
            }
        }
        Err(k) => crate::tr(k, &[]),
    });
    None
}

/// Box around the project-space box `b` in cloud-local space (exact without rotation; the GPU
/// clips each point in project space anyway).
fn local_box(r: &PointCloudRef, origin: [f64; 3], b: ([f64; 3], [f64; 3])) -> Aabb {
    let mut out: Option<Aabb> = None;
    for k in 0..8 {
        let p = [
            if k & 1 == 0 { b.0[0] } else { b.1[0] },
            if k & 2 == 0 { b.0[1] } else { b.1[1] },
            if k & 4 == 0 { b.0[2] } else { b.1[2] },
        ];
        let l = to_local(r, origin, p);
        let o = out.get_or_insert(Aabb { min: l, max: l });
        for a in 0..3 {
            o.min[a] = o.min[a].min(l[a]);
            o.max[a] = o.max[a].max(l[a]);
        }
    }
    out.unwrap_or(Aabb {
        min: [0.0; 3],
        max: [0.0; 3],
    })
}

/// sRGB color of point `i` in `mode`.
pub fn color_of(d: &Data, mode: ColorMode, i: usize) -> [u8; 3] {
    let c = &d.cloud;
    let gray = |v: u16| {
        let g = (v >> 8) as u8;
        [g, g, g]
    };
    match mode {
        ColorMode::Rgb if !c.rgb.is_empty() => c.rgb[i],
        ColorMode::Rgb | ColorMode::Intensity if !c.intensity.is_empty() => gray(c.intensity[i]),
        ColorMode::Elevation | ColorMode::Rgb | ColorMode::Intensity => {
            let t = ((c.pos[i][2] - d.z.0) / (d.z.1 - d.z.0).max(1e-6)).clamp(0.0, 1.0);
            ramp(t)
        }
        ColorMode::Single => [214, 128, 48],
    }
}

/// Blue (low) to green to red (high).
fn ramp(t: f32) -> [u8; 3] {
    let (r, g, b) = if t < 0.5 {
        let k = t * 2.0;
        (0.0, k, 1.0 - k)
    } else {
        let k = (t - 0.5) * 2.0;
        (k, 1.0 - k, 0.0)
    };
    [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8]
}

/// Points of every visible cloud for a camera at `eye` (project meters), within `budget` in all,
/// shared by point count; `clip` is the section box.
pub fn select_points(
    clouds: &[Entry],
    eye: [f32; 3],
    clip: Option<([f32; 3], [f32; 3])>,
    budget: usize,
) -> Vec<PointVertex> {
    select_colored(clouds, eye, clip, budget, None)
}

/// As `select_points`, with deviation colors where `heat` measured the cloud.
pub fn select_colored(
    clouds: &[Entry],
    eye: [f32; 3],
    clip: Option<([f32; 3], [f32; 3])>,
    budget: usize,
    heat: Option<&Heat>,
) -> Vec<PointVertex> {
    let wide = |p: [f32; 3]| p.map(f64::from);
    let clip = clip.map(|(a, b)| (wide(a), wide(b)));
    select_from(clouds, wide(eye), clip, budget, heat, [0.0; 3])
}

/// `eye` and `clip` in project coordinates; the vertices are measured from `zero`, taken off
/// in f64.
fn select_from(
    clouds: &[Entry],
    eye: [f64; 3],
    clip: Option<([f64; 3], [f64; 3])>,
    budget: usize,
    heat: Option<&Heat>,
    zero: [f64; 3],
) -> Vec<PointVertex> {
    let vis: Vec<&Entry> = clouds
        .iter()
        .filter(|e| e.r.visible && !e.data.cloud.is_empty())
        .collect();
    let total: usize = vis.iter().map(|e| e.data.cloud.len()).sum();
    let mut out = Vec::with_capacity(budget.min(total));
    for e in vis {
        let (r, d) = (&e.r, &e.data);
        let share = (budget as f64 * d.cloud.len() as f64 / total.max(1) as f64) as usize;
        let o = d.cloud.origin;
        let eye_l = to_local(r, o, eye);
        let clip_l = clip.map(|b| local_box(r, o, b));
        let sel = d.tree.select_clipped(&d.cloud.pos, eye_l, share, clip_l.as_ref());
        let dev = heat.and_then(|h| h.of(&e.data).map(|v| (v, h.tol, h.max)));
        for i in d.tree.visible(&sel, &d.cloud.pos, clip_l.as_ref()) {
            let w = r.place(d.cloud.world(i as usize));
            let [cr, cg, cb] = match dev {
                Some((v, tol, max)) => {
                    ddc_io::pointcloud::analysis::heat_signed(v[i as usize], tol, max)
                }
                None => color_of(d, r.color, i as usize),
            };
            out.push(PointVertex {
                pos: std::array::from_fn(|k| (w[k] - zero[k]) as f32),
                size_px: r.point_px.clamp(1.0, 16.0),
                rgba: [cr, cg, cb, 255],
            });
        }
    }
    out
}

/// The points of this frame; `None` when there is no visible cloud. Reselects when a setting
/// changed, the section box moved, or the eye moved by more than 2 % of the clouds' size.
pub fn frame_for(eye: [f32; 3], clip: Option<([f32; 3], [f32; 3])>) -> Option<PointFrame> {
    with(|s| {
        if !s.clouds.iter().any(|e| e.r.visible) {
            s.cache = None;
            return None;
        }
        let reach = s
            .clouds
            .iter()
            .filter_map(|e| e.data.tree.nodes.first())
            .map(|n| n.bounds.max[0] - n.bounds.min[0])
            .fold(1.0f32, f32::max);
        // eye and box come in scene coordinates; points are selected in project ones
        let zero = [s.xy0[0], s.xy0[1], s.z0];
        let up = |p: [f32; 3]| -> [f64; 3] { std::array::from_fn(|k| f64::from(p[k]) + zero[k]) };
        let (z0, xy0) = (s.z0.to_bits(), s.xy0.map(f64::to_bits));
        if let Some((k, f)) = &s.cache {
            let moved = (0..3)
                .map(|a| (k.eye[a] - eye[a]).powi(2))
                .sum::<f32>()
                .sqrt();
            if k.rev == s.rev && k.clip == clip && k.z0 == z0 && k.xy0 == xy0 && moved < reach * 0.02 {
                return Some(f.clone());
            }
        }
        s.frames += 1;
        let around = clip.map(|(a, b)| (up(a), up(b)));
        let pts = select_from(&s.clouds, up(eye), around, s.budget, s.heat.as_deref(), zero);
        let f = PointFrame {
            rev: s.frames,
            points: pts.into(),
        };
        s.cache = Some((
            Key {
                rev: s.rev,
                eye,
                clip,
                z0,
                xy0,
            },
            f.clone(),
        ));
        Some(f)
    })
}

/// Shift that brings survey coordinates near the origin, whole meters; `None` if already near.
pub fn auto_offset(c: &Cloud) -> Option<[f64; 3]> {
    let b = c.bounds()?;
    let lo = c.origin;
    let cx = lo[0] + 0.5 * (b.min[0] + b.max[0]) as f64;
    let cy = lo[1] + 0.5 * (b.min[1] + b.max[1]) as f64;
    if cx.abs() < FAR_M && cy.abs() < FAR_M {
        return None;
    }
    Some([
        -(lo[0] + b.min[0] as f64).floor(),
        -(lo[1] + b.min[1] as f64).floor(),
        0.0,
    ])
}

/// Puts a survey cloud where the others of its survey are, so that their mutual position holds:
/// like a survey cloud already there, else like the terrain, on the site base point, north and
/// map scale (exact at the cloud's middle: the cloud itself keeps its size).
fn join_survey(e: &mut Entry, others: &[PointCloudRef], site: &ddc_model::SiteProps) {
    let base = site.base;
    // only a cloud the import itself had to bring home
    if e.r.offset == [0.0; 3] {
        return;
    }
    let Some(b) = e.data.cloud.bounds() else { return };
    let o = e.data.cloud.origin;
    let at: [f64; 2] = std::array::from_fn(|k| o[k] + 0.5 * f64::from(b.min[k] + b.max[k]));
    let near = |p: [f64; 2]| (at[0] - p[0]).abs() < FAR_M && (at[1] - p[1]).abs() < FAR_M;
    if let Some(r) = others.iter().find(|r| r.pivot != [0.0; 3] && near([r.pivot[0], r.pivot[1]])) {
        (e.r.offset, e.r.pivot, e.r.rotation_deg) = (r.offset, r.pivot, r.rotation_deg);
    } else if (base.0 != 0.0 || base.1 != 0.0) && near([base.0, base.1]) {
        let (s, c) = site.north_deg.to_radians().sin_cos();
        let (x, y) = ((at[0] - base.0) / site.scale, (at[1] - base.1) / site.scale);
        e.r.offset = [x * c - y * s - at[0], x * s + y * c - at[1], -base.2];
        e.r.pivot = [at[0], at[1], 0.0];
        e.r.rotation_deg = site.north_deg;
    }
}

/// Reads and indexes a cloud file (job thread).
pub fn load(path: &std::path::Path, ctl: &crate::jobs::Progress) -> Result<Entry, String> {
    ctl.phase("pointcloud.phase.read", 0.0, 0.8);
    let mut prog = |done: u64, total: u64| {
        ctl.set_total(total);
        ctl.set(done);
        !ctl.is_cancelled()
    };
    let cloud = ddc_io::pointcloud::read_path(path, &mut prog)?;
    if ctl.is_cancelled() {
        return Err(crate::jobs::CANCELLED.into());
    }
    ctl.phase("pointcloud.phase.index", 0.8, 1.0);
    let mut r = PointCloudRef::new(&path.to_string_lossy());
    if let Some(o) = auto_offset(&cloud) {
        r.offset = o;
        r.pivot = [-o[0], -o[1], 0.0];
    }
    Ok(Entry {
        r,
        data: Arc::new(Data::new(cloud)),
    })
}

/// A scanned 8 x 6 m room (walls, floor at 0, ceiling at 2.8 m, every 5 cm) as a cloud for
/// UI pictures (`ui-shot pc-demo WORDS`). Words: `window` opens the Point clouds window;
/// `levels` puts walls on two levels (0 and 3 m) under the scan of both storeys; `dev` adds
/// 6 cm bumps and the deviation colors; `rot` stores the scan in rotated survey coordinates;
/// `pick` arms the floor pick; `busy` shows a measuring job under way; `go0` / `go1` switch
/// the level of a `levels` scene; `bare` leaves out floors and ceilings (walls show in 3D).
pub fn demo(app: &mut EditorApp, what: &str) -> Result<(), String> {
    const WORDS: [&str; 10] = ["window", "plan", "levels", "dev", "rot", "pick", "busy", "go0", "go1", "bare"];
    let w: Vec<&str> = what.split_whitespace().collect();
    if w.iter().any(|x| !WORDS.contains(x)) {
        return Err("pc-demo window|plan|levels|dev|rot|pick|busy|go0|go1|bare".into());
    }
    let has = |k: &str| w.contains(&k);
    if has("go0") || has("go1") {
        let id = app.ed.levels().get(usize::from(has("go1"))).ok_or("pc-demo go: no such level")?.0;
        app.ed.set_level(id);
        return Ok(());
    }
    let two = has("levels") || has("dev") || has("rot");
    let e = |e: ddc_model::Error| e.to_string();
    let t: f64 = app.ed.types[0].layers.iter().sum();
    if two {
        let (lv, wt) = (app.ed.level, app.ed.types[0].id);
        let top = app.ed.model.add_level(&crate::tr("sketch_edit.seed_level2", &[]), 3.0).map_err(e)?;
        for level in [lv, top] {
            for (a, b) in [((0.0, 0.0), (8.0, 0.0)), ((8.0, 0.0), (8.0, 6.0)), ((8.0, 6.0), (0.0, 6.0)), ((0.0, 6.0), (0.0, 0.0))] {
                let s = ddc_model::WallSpec { a, b, level, base_offset: 0.0, height: 2.8, wall_type: wt, offset0: None };
                app.ed.model.add_wall(&s).map_err(e)?;
            }
        }
        app.ed.reload().map_err(e)?;
    }
    let dev = has("dev");
    let (h, step) = (if two { t as f32 / 2.0 } else { 0.0 }, 0.05f32);
    let (x1, y1) = (8.0 - h, 6.0 - h);
    let n = |len: f32| (len / step).round() as i32;
    let mut pts: Vec<[f32; 3]> = vec![];
    let storeys: &[f32] = if two { &[0.0, 3.0] } else { &[0.0] };
    for &z0 in storeys {
        for i in 0..=n(x1 - h) {
            for j in 0..=n(y1 - h) {
                let (x, y) = (h + i as f32 * step, h + j as f32 * step);
                if !has("bare") {
                    pts.push([x, y, z0]);
                    pts.push([x, y, z0 + 2.8]);
                }
            }
        }
        for k in 0..=n(2.8) {
            let z = z0 + k as f32 * step;
            for i in 0..=n(x1 - h) {
                let x = h + i as f32 * step;
                // a bump out of the south wall into the room (in front of the face, red), and
                // one into the west wall (behind it, blue)
                let front = if dev && (5.0..7.0).contains(&x) { 0.06 } else { 0.0 };
                pts.push([x, h + front, z]);
                pts.push([x, y1, z]);
            }
            for j in 0..=n(y1 - h) {
                let y = h + j as f32 * step;
                let behind = if dev && (2.0..4.0).contains(&y) { -0.06 } else { 0.0 };
                pts.push([h + behind, y, z]);
                pts.push([x1, y, z]);
            }
        }
    }
    let mut r = PointCloudRef::new("room_scan.e57");
    r.color = ColorMode::Elevation;
    let mut c = Cloud::default();
    if has("rot") {
        let o = [500_000.0, 5_000_000.0];
        r.offset = [-o[0], -o[1], 0.0];
        r.pivot = [o[0], o[1], 0.0];
        r.rotation_deg = 30.0;
        c.origin = [o[0], o[1], 0.0];
        for p in pts {
            c.pos.push(to_local(&r, c.origin, [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])]));
        }
    } else {
        c.pos = pts;
    }
    add(Entry {
        r,
        data: Arc::new(Data::new(c)),
    });
    if dev {
        let (tris, els) = crate::pointcloud_fit::triangles(&mut app.ed, &[]);
        let vis = clouds();
        let heat = crate::pointcloud_fit::measure(
            tris,
            els,
            &vis,
            crate::pointcloud_fit::TOL,
            crate::pointcloud_fit::REACH,
            &mut |_, _| true,
        )
        .ok_or("the deviation run was cancelled")?;
        set_heat(Some(heat));
    }
    if has("busy") {
        app.pointcloud.measure = Some(Job::spawn("job.title.pointcloud_dev", |ctl| {
            ctl.phase("pointcloud.phase.measure", 0.0, 1.0);
            ctl.set_total(4_000_000);
            for i in 0..600u64 {
                if ctl.is_cancelled() {
                    break;
                }
                ctl.set(i * 5_000);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(crate::jobs::CANCELLED.to_string())
        }));
    }
    if has("pick") {
        set_floor_pick(true);
    }
    // a picture prop, not a project edit: nothing to save
    with(|s| s.written = Some(store::keys(s)));
    app.pointcloud.open = has("window");
    Ok(())
}

/// Window state.
#[derive(Default)]
pub struct PcUi {
    pub open: bool,
    job: Option<(String, Job<Entry>)>,
    msg: Option<String>,
    /// Deviation run of the selection against the clouds.
    measure: Option<Job<Heat>>,
    /// Deviation tolerance, mm (0: not set yet, the default).
    tol_mm: f64,
    /// Reading of the clouds the opened project refers to.
    restore: Option<Job<store::Restored>>,
    /// A pointer is down or a value of the window is being typed: a move is not stored yet.
    holding: bool,
    /// Missing cloud whose file is to be picked.
    locate: Option<usize>,
}

/// What the window asked for this frame; done with the whole app after it.
#[derive(Default)]
struct Act {
    level_at: Option<f64>,
    measure: bool,
    clear_heat: bool,
    ai_undo: bool,
}

pub fn register(a: &mut EditorApp) {
    a.register_command("mgr.pointcloud", |a| {
        a.pointcloud.open = true;
    });
}

/// What a picked file means before reading it.
#[derive(Debug, PartialEq)]
pub enum Pick {
    Read,
    /// RCP/RCS: closed format; the user is told how to export E57.
    Closed,
    Unknown,
}

pub fn classify(p: &std::path::Path) -> Pick {
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "rcp" || ext == "rcs" {
        Pick::Closed
    } else if Format::from_path(p).is_some() {
        Pick::Read
    } else {
        Pick::Unknown
    }
}

fn start(ui: &mut PcUi, path: std::path::PathBuf, cat: &ddc_ui::Catalog) {
    let file = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match classify(&path) {
        Pick::Closed => ui.msg = Some(cat.t("pointcloud.rcp_hint")),
        Pick::Unknown => ui.msg = Some(cat.tf("pointcloud.unsupported", &[("file", &file)])),
        Pick::Read => {
            ui.msg = None;
            let job = Job::spawn("job.title.pointcloud", move |ctl| load(&path, ctl));
            ui.job = Some((file, job));
        }
    }
}

pub fn window(app: &mut EditorApp, ctx: &egui::Context) {
    let typing = app.pointcloud.open && crate::shell::pane_focus::keys_taken(ctx);
    app.pointcloud.holding = typing || ctx.input(|i| i.pointer.any_down());
    if store::frame(app) {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    // a running job is polled even with the window closed
    if let Some((_, job)) = app.pointcloud.job.as_mut() {
        match job.poll() {
            Poll::Running => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Poll::Done(mut e) => {
                let placed: Vec<PointCloudRef> = clouds().into_iter().map(|c| c.r).chain(missing()).collect();
                let site = app.ed.model.site().unwrap_or_default();
                join_survey(&mut e, &placed, &site);
                let n = crate::jobs::count_text(app.sh.cat.lang, e.data.cloud.len() as u64);
                let mut msg = app
                    .sh
                    .cat
                    .tf("pointcloud.loaded", &[("name", &e.r.name), ("n", &n)]);
                if e.r.offset != [0.0; 3] {
                    let (dx, dy) = (
                        format!("{:.0}", e.r.offset[0]),
                        format!("{:.0}", e.r.offset[1]),
                    );
                    msg.push(' ');
                    msg.push_str(
                        &app.sh
                            .cat
                            .tf("pointcloud.moved", &[("dx", &dx), ("dy", &dy)]),
                    );
                }
                if e.data.cloud.file_points > 0 {
                    let lang = app.sh.cat.lang;
                    let total = crate::jobs::count_text(lang, e.data.cloud.file_points);
                    let max = crate::jobs::count_text(lang, ddc_io::pointcloud::MAX_POINTS);
                    msg.push(' ');
                    msg.push_str(
                        &app.sh
                            .cat
                            .tf("pointcloud.thinned", &[("total", &total), ("max", &max)]),
                    );
                }
                app.ed.status = Some(msg);
                add(e);
                app.pointcloud.job = None;
                crate::far_note::arrived(app);
                ctx.request_repaint();
            }
            Poll::Failed(e) => {
                app.pointcloud.msg = Some(e);
                app.pointcloud.job = None;
            }
            Poll::Cancelled => {
                app.pointcloud.msg = Some(app.sh.cat.t("pointcloud.cancelled"));
                app.pointcloud.job = None;
            }
        }
    }
    if let Some(job) = app.pointcloud.measure.as_mut() {
        match job.poll() {
            Poll::Running => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            Poll::Done(h) => {
                app.ed.status = Some(dev_text(&app.sh.cat, &h));
                set_heat(Some(h));
                app.pointcloud.measure = None;
                ctx.request_repaint();
            }
            Poll::Failed(e) => {
                app.pointcloud.msg = Some(e);
                app.pointcloud.measure = None;
            }
            Poll::Cancelled => {
                app.pointcloud.msg = Some(app.sh.cat.t("pointcloud.dev_cancelled"));
                app.pointcloud.measure = None;
            }
        }
    }
    if crate::pointcloud_fit::busy().is_some() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    if !app.pointcloud.open {
        return;
    }
    let th = ddc_ui::theme::of(ctx);
    let mut open = true;
    let mut pick = false;
    let mut act = Act::default();
    let floors = crate::pointcloud_fit::new_floors(&app.ed);
    let has_sel = !app.ed.selection.is_empty();
    {
        let cat = &app.sh.cat;
        let st = &mut app.pointcloud;
        crate::ui_kit::Dialog::new(
            "mgr.pointcloud",
            cat.t("pointcloud.title"),
            crate::ui_kit::DialogSize::Form,
        )
        .open(&mut open)
        .show(ctx, |ui| {
            // jobs, their Cancel and the pick hint stay above the scrolled part, always in sight
            pinned(ui, cat, &th, st);
            // a cloud's settings and the work below are taller than the dialog: it scrolls
            use crate::ui_kit::KitScroll;
            egui::ScrollArea::vertical()
                .id_salt("pointcloud.scroll")
                .auto_shrink([false, true])
                .kit_show(ui, |ui| {
                    body(ui, cat, &th, st, &mut pick);
                    work(ui, cat, &th, st, floors.as_deref(), has_sel, &mut act);
                });
        });
    }
    app.pointcloud.open = open;
    if let Some(z) = act.level_at {
        let name = app.ed.next_level_name(z);
        app.ed.status = Some(match app.ed.try_add_level(&name, z) {
            Ok(_) => app.sh.cat.tf("pointcloud.level_made", &[("name", &name)]),
            Err(e) => e,
        });
    }
    if act.clear_heat {
        set_heat(None);
    }
    if act.ai_undo && ai_undo() {
        app.ed.status = Some(app.sh.cat.t("pointcloud.ai_undone"));
    }
    if act.measure {
        start_measure(app);
    }
    if let Some(i) = app.pointcloud.locate.take() {
        let title = app.sh.cat.t("pointcloud.title");
        let dlg = crate::file_pick::Dlg::new().add_filter(title, &Format::EXTENSIONS);
        dlg.pick_one(app, move |app, p| relocate(app, i, &p));
    }
    if pick {
        let c = &app.sh.cat;
        let mut exts: Vec<&str> = Format::EXTENSIONS.to_vec();
        exts.extend(["rcp", "rcs"]);
        let dlg = crate::file_pick::Dlg::new().add_filter(c.t("pointcloud.title"), &exts);
        dlg.pick_one(app, |app, p| start(&mut app.pointcloud, p, &app.sh.cat));
    }
}

/// A cloud job under way: what Cancel stops.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Load,
    Restore,
    Measure,
    Fit,
}

/// One running cloud job: its picture, the line the window shows and the tip of its Cancel.
struct Run {
    kind: Kind,
    view: crate::jobs::JobView,
    text: String,
    tip: String,
}

/// The cloud jobs under way: reading a file, reading the project's clouds, the deviation run,
/// the plan slice or floor search.
fn runs(cat: &ddc_ui::Catalog, st: &PcUi) -> Vec<Run> {
    let n = |x: u64| crate::jobs::count_text(cat.lang, x);
    let mut out = vec![];
    let mut push = |kind, view: crate::jobs::JobView, key: &str, extra: &[(&str, &str)], tip: &str| {
        let (d, t) = (n(view.counts.0), n(view.counts.1));
        let mut args = vec![("done", d.as_str()), ("total", t.as_str())];
        args.extend_from_slice(extra);
        let text = cat.tf(key, &args);
        out.push(Run { kind, view, text, tip: cat.t(tip) });
    };
    if let Some((file, job)) = st.job.as_ref() {
        let v = job.view(&[], Some(file.clone()));
        push(Kind::Load, v, "pointcloud.loading", &[("file", file.as_str())], "pointcloud.cancel_tip");
    }
    if let Some(job) = st.restore.as_ref() {
        let v = job.view(&[], None);
        push(Kind::Restore, v, "pointcloud.restoring", &[], "pointcloud.restore_cancel_tip");
    }
    if let Some(job) = st.measure.as_ref() {
        let v = job.view(&[], None);
        push(Kind::Measure, v, "pointcloud.measuring", &[], "pointcloud.dev_cancel_tip");
    }
    if let Some(v) = crate::pointcloud_fit::busy_view() {
        let what = cat.t(v.title);
        push(Kind::Fit, v, "pointcloud.working", &[("what", what.as_str())], "pointcloud.work_cancel_tip");
    }
    out
}

/// The cloud job under way for the status bar, its task card and Esc, while the window is
/// closed. Open, the window shows the job with its Cancel and Esc only closes the window.
pub fn task_view(app: &EditorApp) -> Option<crate::jobs::JobView> {
    if app.pointcloud.open {
        return None;
    }
    runs(&app.sh.cat, &app.pointcloud).into_iter().next().map(|r| r.view)
}

/// Stops the job [`task_view`] shows.
pub fn task_cancel(app: &mut EditorApp) {
    if let Some(r) = runs(&app.sh.cat, &app.pointcloud).first() {
        cancel_run(&app.pointcloud, r.kind);
    }
}

fn cancel_run(st: &PcUi, k: Kind) {
    match k {
        Kind::Load => st.job.iter().for_each(|(_, j)| j.cancel()),
        Kind::Restore => st.restore.iter().for_each(Job::cancel),
        Kind::Measure => st.measure.iter().for_each(Job::cancel),
        Kind::Fit => crate::pointcloud_fit::cancel_busy(),
    }
}

/// Stage, time run and time left of a job in words: «Reading points · Elapsed 0:12 · about
/// 2 min left».
fn run_time(cat: &ddc_ui::Catalog, v: &crate::jobs::JobView) -> String {
    let mut parts = vec![cat.t(v.stage)];
    parts.push(cat.tf("load.elapsed", &[("t", &crate::jobs::clock(v.elapsed))]));
    if let Some(left) = v.eta {
        parts.push(crate::shell::tasks_ui::time_left(cat, left));
    }
    parts.join(" · ")
}

/// The top of the window, never scrolled away: each job under way with its bar, counts, stage,
/// time and Cancel, the last job's outcome, and the hint while the floor pick is armed.
fn pinned(ui: &mut egui::Ui, cat: &ddc_ui::Catalog, th: &ddc_ui::Theme, st: &mut PcUi) {
    use ddc_ui::widgets::Button;
    let list = runs(cat, st);
    let mut stop = None;
    for r in &list {
        ui.add(egui::Label::new(r.text.as_str()).wrap());
        crate::shell::tasks_ui::run_bar(ui, th, &r.view);
        ui.horizontal(|ui| {
            let cw = crate::shell::tasks_ui::CANCEL_W;
            let w = (ui.available_width() - cw - ui.spacing().item_spacing.x).max(40.0);
            ui.allocate_ui_with_layout(
                egui::vec2(w, 0.0),
                egui::Layout::top_down(crate::ui_kit::text_side(ui)),
                |ui| {
                    ui.set_max_width(w);
                    let t = egui::RichText::new(run_time(cat, &r.view))
                        .font(th.font(ddc_ui::theme::Role::Caption))
                        .color(th.c("text.secondary"));
                    ui.add(egui::Label::new(t).wrap());
                },
            );
            let l = if r.view.cancelling { cat.t("job.cancelling") } else { cat.t("pointcloud.cancel") };
            let b = crate::off_why::gate(ui, !r.view.cancelling, "busy", |ui| {
                Button::secondary(&l).min_width(cw).tooltip(&r.tip, "").show(ui, th)
            });
            if b.inner.clicked() {
                stop = Some(r.kind);
            }
        });
    }
    if let Some(k) = stop {
        cancel_run(st, k);
    }
    if let Some(m) = &st.msg {
        crate::ui_kit::error_note(ui, m);
    }
    if floor_pick() {
        let t = egui::RichText::new(cat.t("pointcloud.pick_floor_hint")).color(th.c("accent"));
        ui.add(egui::Label::new(t).wrap());
    }
    if !list.is_empty() || st.msg.is_some() || floor_pick() {
        ui.separator();
    }
}

fn body(
    ui: &mut egui::Ui,
    cat: &ddc_ui::Catalog,
    th: &ddc_ui::Theme,
    st: &mut PcUi,
    pick: &mut bool,
) {
    use ddc_ui::widgets::Button;
    let busy = st.job.is_some();
    let (add_l, add_tip, busy_tip) = (
        cat.t("pointcloud.add"),
        cat.t("pointcloud.add_tip"),
        cat.t("pointcloud.busy"),
    );
    let r = ui
        .add_enabled_ui(!busy, |ui| {
            Button::primary(&add_l).at_once().tooltip(&add_tip, "").show(ui, th)
        })
        .inner;
    if busy {
        r.why_hover(busy_tip);
    } else if r.clicked() {
        *pick = true;
    }
    let list = clouds();
    let absent = missing();
    if list.is_empty() && absent.is_empty() {
        ui.label(cat.t("pointcloud.empty"));
    }
    let reading = st.restore.is_some();
    for (i, r) in absent.iter().enumerate() {
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong(&r.name).on_hover_text(&r.path);
            ui.label(cat.t(if reading {
                "pointcloud.phase.read"
            } else {
                "pointcloud.missing"
            }));
        });
        // the reading on open lands by position: nothing is removed under it
        if !reading {
            let (rm, rt) = (cat.t("pointcloud.remove"), cat.t("pointcloud.remove_tip"));
            let gone = ui.horizontal(|ui| {
                if Button::secondary(&cat.t("src.watch.locate")).show(ui, th).clicked() {
                    st.locate = Some(i);
                }
                Button::quiet(&rm).tooltip(&rt, "").show(ui, th).clicked()
            });
            if gone.inner {
                remove_missing(i);
                break;
            }
        }
    }
    for (i, e) in list.iter().enumerate() {
        ui.separator();
        let mut r = e.r.clone();
        let n = crate::jobs::count_text(cat.lang, e.data.cloud.len() as u64);
        ui.horizontal(|ui| {
            ui.strong(&r.name).on_hover_text(&r.path);
            ui.label(cat.tf("pointcloud.points", &[("n", &n)]));
        });
        ddc_ui::widgets::checkbox(ui, th, &mut r.visible, &cat.t("pointcloud.visible"));
        ui.label(cat.t("pointcloud.color"));
        let modes = [
            ColorMode::Rgb,
            ColorMode::Intensity,
            ColorMode::Elevation,
            ColorMode::Single,
        ];
        let names = [
            cat.t("pointcloud.color.rgb"),
            cat.t("pointcloud.color.intensity"),
            cat.t("pointcloud.color.elevation"),
            cat.t("pointcloud.color.single"),
        ];
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let cur = modes.iter().position(|m| *m == r.color).unwrap_or(0);
        if let Some(k) = ddc_ui::widgets::radio_group(ui, th, &refs, cur) {
            r.color = modes[k];
        }
        let lbl = cat.t("pointcloud.size");
        let mut px = f64::from(r.point_px);
        num(ui, th, cat, (i, "size", 0), &lbl, &mut px, 1, (1.0, 16.0));
        r.point_px = px as f32;
        let lbl = cat.t("pointcloud.offset");
        ui.label(&lbl);
        // long survey offsets take the next line rather than run past the window
        ui.horizontal_wrapped(|ui| {
            for (k, v) in r.offset.iter_mut().enumerate() {
                let id = egui::Id::new(("pointcloud", (i, "offset", k)));
                let units = crate::units::active_units();
                let nf = ddc_ui::widgets::NumberFormat::for_lang(cat.lang);
                let shown = crate::shell::drawing_kit::fmt_offset(*v, units, nf, 3);
                let w = field_w(ui, th, &shown);
                crate::shell::drawing_kit::offset_field(ui, th, id, (id.with("lbl"), &lbl), v, units, nf, 3, w);
            }
        });
        let lbl = cat.t("pointcloud.rotation");
        num(
            ui,
            th,
            cat,
            (i, "rotation", 0),
            &lbl,
            &mut r.rotation_deg,
            2,
            (-360.0, 360.0),
        );
        set_ref(i, r);
        let (rm, rt) = (cat.t("pointcloud.remove"), cat.t("pointcloud.remove_tip"));
        if Button::quiet(&rm).tooltip(&rt, "").show(ui, th).clicked() {
            remove(i);
            break;
        }
    }
    ui.separator();
    let lbl = cat.t("pointcloud.budget");
    let mut m = budget() as f64 / 1e6;
    let before = m;
    num(
        ui,
        th,
        cat,
        (usize::MAX, "budget", 0),
        &lbl,
        &mut m,
        1,
        (0.1, 50.0),
    );
    if m != before {
        set_budget((m * 1e6) as usize);
    }
}

/// Status text of a finished deviation run.
pub fn dev_text(cat: &ddc_ui::Catalog, h: &Heat) -> String {
    let s = &h.stats;
    if s.n == 0 {
        return cat.t("pointcloud.dev_none");
    }
    let mm = |v: f64| format!("{:.0}", v * 1000.0);
    cat.tf(
        "pointcloud.dev_result",
        &[
            ("n", &crate::jobs::count_text(cat.lang, s.n as u64)),
            ("pct", &format!("{:.0}", 100.0 * s.within as f64 / s.n as f64)),
            ("tol", &mm(s.tol)),
            ("p95", &mm(s.p95)),
            ("max", &mm(s.max)),
        ],
    )
}

/// Measures the selection (every element when nothing is selected) against the visible clouds
/// in a job: triangles are taken here, distances in the job.
fn start_measure(app: &mut EditorApp) {
    let vis: Vec<Entry> = clouds().into_iter().filter(|e| e.r.visible).collect();
    let sels = app.ed.selection.clone();
    let (tris, n) = crate::pointcloud_fit::triangles(&mut app.ed, &sels);
    if tris.is_empty() || vis.is_empty() {
        app.pointcloud.msg = Some(app.sh.cat.t("pointcloud.dev_no_model"));
        return;
    }
    app.pointcloud.msg = None;
    let tol = tol_m(&app.pointcloud);
    app.pointcloud.measure = Some(Job::spawn("job.title.pointcloud_dev", move |ctl| {
        ctl.phase("pointcloud.phase.measure", 0.0, 1.0);
        let mut step = |d: u64, t: u64| {
            ctl.set_total(t);
            ctl.set(d);
            !ctl.is_cancelled()
        };
        crate::pointcloud_fit::measure(tris, n, &vis, tol, crate::pointcloud_fit::REACH, &mut step)
            .ok_or_else(|| crate::jobs::CANCELLED.to_string())
    }));
}

fn tol_m(st: &PcUi) -> f64 {
    if st.tol_mm > 0.0 {
        st.tol_mm / 1000.0
    } else {
        crate::pointcloud_fit::TOL
    }
}

/// What was cancelled, with the button that starts it again: true when pressed.
fn cancelled_row(ui: &mut egui::Ui, cat: &ddc_ui::Catalog, th: &ddc_ui::Theme, key: &str) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.label(cat.t(key));
        ddc_ui::widgets::Button::secondary(&cat.t("ai.common.retry")).show(ui, th).clicked()
    })
    .inner
}

/// A height of the scan with its unit, in the units of the project.
fn height(cat: &ddc_ui::Catalog, v: f64, u: crate::units::Units) -> String {
    crate::units::display_length_lang(v, u, cat.lang)
}

/// Plan slice, floors to make levels at, and the deviation of the model from the scan.
fn work(
    ui: &mut egui::Ui,
    cat: &ddc_ui::Catalog,
    th: &ddc_ui::Theme,
    st: &mut PcUi,
    floors: Option<&[f64]>,
    has_sel: bool,
    act: &mut Act,
) {
    use ddc_ui::widgets::Button;
    let any = clouds().iter().any(|e| e.r.visible);
    ui.separator();
    let mut on = slice_on();
    let (lo, hi) = crate::pointcloud_fit::BAND;
    let tip = cat.tf("pointcloud.slice_tip", &[("lo", &height(cat, lo, crate::units::active_units())), ("hi", &height(cat, hi, crate::units::active_units()))]);
    ddc_ui::widgets::checkbox(ui, th, &mut on, &cat.t("pointcloud.slice_on")).on_hover_text(tip);
    if on != slice_on() {
        set_slice_on(on);
        if on {
            crate::pointcloud_fit::retry_slice();
        } else {
            crate::pointcloud_fit::cancel_slice();
        }
    }
    if on && crate::pointcloud_fit::slice_cancelled() && cancelled_row(ui, cat, th, "pointcloud.slice_cancelled") {
        crate::pointcloud_fit::retry_slice();
    }
    ui.separator();
    ui.strong(cat.t("pointcloud.floors"));
    let picking = floor_pick();
    let (l, t) = if picking {
        (cat.t("pointcloud.pick_floor_stop"), cat.t("pointcloud.pick_floor_stop_tip"))
    } else {
        (cat.t("pointcloud.pick_floor"), cat.t("pointcloud.pick_floor_tip"))
    };
    let r = ui
        .add_enabled_ui(any, |ui| Button::secondary(&l).tooltip(&t, "").show(ui, th))
        .inner;
    if !any {
        r.why_hover(cat.t("pointcloud.dev_no_cloud"));
    } else if r.clicked() {
        set_floor_pick(!picking);
    }
    let floors = floors.unwrap_or_default();
    if crate::pointcloud_fit::floors_cancelled() {
        if cancelled_row(ui, cat, th, "pointcloud.floors_cancelled") {
            crate::pointcloud_fit::retry_floors();
        }
    } else if floors.is_empty() && crate::pointcloud_fit::busy().is_none() {
        ui.label(cat.t("pointcloud.floors_none"));
    }
    for &z in floors.iter().take(12) {
        ui.horizontal(|ui| {
            ui.label(cat.tf("pointcloud.floor_at", &[("z", &height(cat, z, crate::units::active_units()))]));
            let (l, t) = (cat.t("pointcloud.floor_add"), cat.t("pointcloud.floor_add_tip"));
            if Button::secondary(&l).tooltip(&t, "").show(ui, th).clicked() {
                act.level_at = Some(z);
            }
        });
    }
    ui.separator();
    ui.strong(cat.t("pointcloud.dev"));
    if st.tol_mm <= 0.0 {
        st.tol_mm = crate::pointcloud_fit::TOL * 1000.0;
    }
    let lbl = cat.t("pointcloud.dev_tol");
    num(ui, th, cat, (usize::MAX, "tol", 0), &lbl, &mut st.tol_mm, 0, (1.0, 100.0));
    let busy = st.measure.is_some();
    let run = if has_sel { cat.t("pointcloud.dev_run") } else { cat.t("pointcloud.dev_run_all") };
    let tip = cat.t("pointcloud.dev_run_tip");
    let r = ui
        .add_enabled_ui(any && !busy, |ui| Button::primary(&run).tooltip(&tip, "").show(ui, th))
        .inner;
    if !any {
        r.why_hover(cat.t("pointcloud.dev_no_cloud"));
    } else if busy {
        r.why_hover(cat.t("pointcloud.busy"));
    } else if r.clicked() {
        act.measure = true;
    }
    if let Some(h) = heat() {
        ui.label(dev_text(cat, &h));
        let mm = |v: f32| format!("{:.0}", v * 1000.0);
        ui.label(cat.tf("pointcloud.dev_legend", &[("tol", &mm(h.tol)), ("max", &mm(h.max))]));
        if h.stats.n > 0 {
            let n = |v: usize| crate::jobs::count_text(cat.lang, v as u64);
            let shift = format!("{:+.0}", h.stats.mean_signed * 1000.0);
            ui.label(cat.tf(
                "pointcloud.dev_sides",
                &[("front", &n(h.stats.front)), ("behind", &n(h.stats.behind)), ("shift", &shift)],
            ));
        }
        let (l, t) = (cat.t("pointcloud.dev_clear"), cat.t("pointcloud.dev_clear_tip"));
        if Button::quiet(&l).tooltip(&t, "").show(ui, th).clicked() {
            act.clear_heat = true;
        }
    }
    if ai_changed() {
        ui.separator();
        let (l, t) = (cat.t("pointcloud.ai_undo"), cat.t("pointcloud.ai_undo_tip"));
        if Button::secondary(&l).tooltip(&t, "").show(ui, th).clicked() {
            act.ai_undo = true;
        }
    }
}

/// Narrowest number field of the window, points.
const FIELD_W: f32 = 80.0;

/// Width of a field that shows `text` whole.
fn field_w(ui: &egui::Ui, th: &ddc_ui::Theme, text: &str) -> f32 {
    let font = th.font(ddc_ui::theme::Role::Body);
    let tw = ui.painter().layout_no_wrap(text.to_owned(), font, egui::Color32::PLACEHOLDER).size().x;
    (tw + 2.0 * th.d().pad_x + 4.0).max(FIELD_W)
}

/// A labelled number field, as wide as its value; `salt` keeps fields of different clouds apart.
#[allow(clippy::too_many_arguments)]
fn num(
    ui: &mut egui::Ui,
    th: &ddc_ui::Theme,
    cat: &ddc_ui::Catalog,
    salt: (usize, &str, usize),
    label: &str,
    v: &mut f64,
    decimals: usize,
    (lo, hi): (f64, f64),
) {
    use ddc_ui::widgets::{field::format_number, NumberField, NumberFormat};
    let nf = NumberFormat::for_lang(cat.lang);
    // as wide as the value it shows: a survey offset of -5,000,000 is never cut
    let w = field_w(ui, th, &format_number(*v, decimals, nf));
    ui.horizontal(|ui| {
        let id = egui::Id::new(("pointcloud", salt));
        if salt.2 == 0 {
            ui.label(label);
        }
        NumberField::new(id, v, nf)
            .labelled_by(id.with("lbl"), label)
            .decimals(decimals)
            .range(lo, hi)
            .width(w)
            .show(ui, th);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_heights_follow_the_project_units() {
        use crate::units::Units;
        let en = ddc_ui::Catalog::new(ddc_ui::Lang::En);
        assert!(height(&en, 2.8, Units::Metric).ends_with("mm"), "{}", height(&en, 2.8, Units::Metric));
        let feet = height(&en, 3.048, Units::Imperial);
        assert!(feet.contains('\''), "{feet}");
        for key in ["pointcloud.floor_at", "pointcloud.slice_tip"] {
            for &lang in ddc_ui::Lang::ALL {
                let text = ddc_ui::Catalog::new(lang).t(key);
                // as a word of its own: the Kazakh for "and" begins with the same letter
                for unit in ["} m", "} mm", "} \u{43c}", "} \u{43c}\u{43c}"] {
                    let mut after = text.match_indices(unit).map(|(i, s)| &text[i + s.len()..]);
                    assert!(after.all(|t| t.starts_with(char::is_alphabetic)), "{}: {text}", lang.code());
                }
            }
        }
    }

    fn entry(n: usize, rgb: bool) -> Entry {
        let mut c = Cloud {
            origin: [100.0, 200.0, 0.0],
            ..Default::default()
        };
        for i in 0..n {
            c.pos.push([
                (i % 100) as f32 * 0.1,
                (i / 100 % 100) as f32 * 0.1,
                (i / 10_000) as f32 * 0.1,
            ]);
            if rgb {
                c.rgb.push([10, 20, 30]);
            }
        }
        Entry {
            r: PointCloudRef::new("a.las"),
            data: Arc::new(Data::new(c)),
        }
    }

    /// Frames the assistant's copy, or a real open, goes through; `true` once the scan is freed.
    fn freed(scan: &std::sync::Weak<Data>) -> bool {
        let end = web_time::Instant::now() + std::time::Duration::from_secs(5);
        while scan.upgrade().is_some() && web_time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        scan.upgrade().is_none()
    }

    #[test]
    fn adding_moving_and_removing_a_cloud_are_one_undo_step_each() {
        use crate::{editor::Editor, shell::EditorApp};
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut a = EditorApp::new(Editor::start_project().unwrap(), None, "test".into());
        store::frame(&mut a);
        let listed = || clouds().len() + missing().len();
        let steps = a.ed.undo_len();
        with(|s| s.clouds.push(entry(1000, false)));
        store::frame(&mut a);
        assert_eq!((a.ed.undo_len(), listed()), (steps + 1, 1), "added");
        let mut r = clouds()[0].r.clone();
        r.offset = [1.0, 2.0, 0.0];
        set_ref(0, r.clone());
        store::frame(&mut a);
        assert_eq!(a.ed.undo_len(), steps + 2, "moved");
        r.visible = false;
        set_ref(0, r);
        store::frame(&mut a);
        assert_eq!(a.ed.undo_len(), steps + 2, "hiding is not a step");
        remove(0);
        store::frame(&mut a);
        assert_eq!((a.ed.undo_len(), listed()), (steps + 3, 0), "removed");
        a.ed.undo();
        store::frame(&mut a);
        assert_eq!(listed(), 1, "the removed cloud is listed again");
        a.ed.undo();
        a.ed.undo();
        store::frame(&mut a);
        assert_eq!(listed(), 0, "and the adding is taken back");
        assert_eq!(a.ed.model.pointclouds_json().unwrap(), None);
    }

    /// A project moved without its scans: pointing at one file brings it back where it was placed,
    /// with the scan that lay beside it.
    #[test]
    fn a_missing_cloud_is_found_again_and_keeps_its_place() {
        use crate::{editor::Editor, shell::EditorApp};
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("ocd-pc-locate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["hall.xyz", "yard.xyz"] {
            std::fs::write(dir.join(f), "0 0 0\n1 0 0\n0 1 0\n0 0 1\n").unwrap();
        }
        let mut a = EditorApp::new(Editor::start_project().unwrap(), None, "test".into());
        store::frame(&mut a);
        let gone = |f: &str| {
            let mut r = PointCloudRef::new(&dir.join("gone").join(f).to_string_lossy());
            r.offset = [5.0, 6.0, 7.0];
            r
        };
        with(|s| s.missing = vec![gone("hall.xyz"), gone("yard.xyz")]);
        store::frame(&mut a);
        let steps = a.ed.undo_len();
        relocate(&mut a, 0, &dir.join("hall.xyz"));
        for _ in 0..500 {
            if !store::frame(&mut a) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(missing().is_empty(), "{:?}", a.pointcloud.msg);
        let list = clouds();
        assert_eq!(list.len(), 2);
        for (e, f) in list.iter().zip(["hall.xyz", "yard.xyz"]) {
            assert_eq!((e.r.offset, e.data.cloud.len()), ([5.0, 6.0, 7.0], 4));
            assert_eq!(std::path::Path::new(&e.r.path), dir.join(f));
        }
        assert_eq!(a.ed.undo_len(), steps + 1, "one step");
        assert!(a.ed.model.pointclouds_json().unwrap().unwrap().contains("hall.xyz"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_project_lets_the_old_scan_go_and_an_assistants_copy_keeps_it() {
        use crate::{editor::Editor, shell::EditorApp};
        let mut a = EditorApp::new(Editor::start_project().unwrap(), None, "test".into());
        store::frame(&mut a);
        let e = entry(1000, false);
        let scan = Arc::downgrade(&e.data);
        with(|s| s.clouds.push(e));
        store::frame(&mut a);
        // the assistant's copy and back: no file is read again
        let kept = a.ed.model.to_bytes().unwrap();
        a.ed.replace_model(ddc_model::Model::open(":memory:").unwrap()).unwrap();
        store::frame(&mut a);
        assert!(scan.upgrade().is_some());
        a.ed.replace_model(ddc_model::Model::from_bytes(&kept).unwrap()).unwrap();
        store::frame(&mut a);
        assert!(scan.upgrade().is_some(), "the scan came back");
        a.ed.new_project().unwrap();
        crate::project_ui::after_swap(&mut a);
        store::frame(&mut a);
        assert!(freed(&scan), "a closed project's scan stays in memory");
    }

    #[test]
    fn local_and_place_are_inverse() {
        let mut r = PointCloudRef::new("a.e57");
        r.offset = [5.0, -3.0, 1.0];
        r.rotation_deg = 30.0;
        let o = [100.0, 200.0, 0.0];
        let l = to_local(&r, o, [7.5, 2.25, 3.0]);
        let back = r.place([o[0] + l[0] as f64, o[1] + l[1] as f64, o[2] + l[2] as f64]);
        assert!(
            (back[0] - 7.5).abs() < 1e-4
                && (back[1] - 2.25).abs() < 1e-4
                && (back[2] - 3.0).abs() < 1e-4,
            "{back:?}"
        );
    }

    #[test]
    fn selection_keeps_the_budget_and_places_points() {
        let e = entry(50_000, true);
        let pts = select_points(std::slice::from_ref(&e), [105.0, 205.0, 10.0], None, 20_000);
        assert!(!pts.is_empty() && pts.len() <= 20_000, "{}", pts.len());
        assert!(pts
            .iter()
            .all(|p| p.pos[0] >= 100.0 && p.pos[0] < 110.0 && p.rgba == [10, 20, 30, 255]));
        let mut hidden = e.clone();
        hidden.r.visible = false;
        assert!(select_points(&[hidden], [0.0; 3], None, 20_000).is_empty());
    }

    #[test]
    fn section_box_cuts_points_in_project_space() {
        let e = entry(50_000, false);
        let b = ([101.0, 201.0, 0.0], [102.0, 202.0, 0.15]);
        let pts = select_points(
            std::slice::from_ref(&e),
            [101.5, 201.5, 5.0],
            Some(b),
            usize::MAX,
        );
        assert!(!pts.is_empty());
        assert!(pts
            .iter()
            .all(|p| (0..3).all(|k| p.pos[k] >= b.0[k] - 1e-3 && p.pos[k] <= b.1[k] + 1e-3)));
    }

    #[test]
    fn colors_fall_back_from_rgb_to_intensity_to_height() {
        let e = entry(20_000, false);
        let lo = color_of(&e.data, ColorMode::Rgb, 0);
        let hi = color_of(&e.data, ColorMode::Rgb, 19_999);
        assert!(lo[2] > lo[0] && hi[0] > hi[2], "{lo:?} {hi:?}");
        assert_eq!(color_of(&e.data, ColorMode::Single, 0), [214, 128, 48]);
        let mut c = e.data.cloud.clone();
        c.intensity = vec![65535; c.len()];
        let d = Data::new(c);
        assert_eq!(color_of(&d, ColorMode::Intensity, 3), [255, 255, 255]);
    }

    #[test]
    fn survey_coordinates_are_shifted_near_the_origin() {
        let c = Cloud {
            origin: [500_000.0, 5_400_000.0, 100.0],
            pos: vec![[0.5, 0.5, 0.0], [10.0, 10.0, 1.0]],
            ..Default::default()
        };
        assert_eq!(auto_offset(&c), Some([-500_000.0, -5_400_000.0, 0.0]));
        let near = Cloud {
            pos: vec![[1.0, 1.0, 1.0]],
            ..Default::default()
        };
        assert_eq!(auto_offset(&near), None);
    }

    fn survey_tile(e: f64, n: f64) -> Entry {
        let cloud = Cloud {
            origin: [e, n, 100.0],
            pos: vec![[0.5, 0.5, 0.0], [10.0, 10.0, 1.0]],
            ..Default::default()
        };
        let mut r = PointCloudRef::new("tile.las");
        if let Some(o) = auto_offset(&cloud) {
            r.offset = o;
            r.pivot = [-o[0], -o[1], 0.0];
        }
        Entry {
            r,
            data: Arc::new(Data::new(cloud)),
        }
    }

    #[test]
    fn two_tiles_of_one_survey_keep_their_mutual_position() {
        let a = survey_tile(500_000.0, 5_400_000.0);
        let mut b = survey_tile(500_040.0, 5_400_000.0);
        join_survey(&mut b, std::slice::from_ref(&a.r), &Default::default());
        let (pa, pb) = (a.r.place(a.data.cloud.world(0)), b.r.place(b.data.cloud.world(0)));
        assert!((pb[0] - pa[0] - 40.0).abs() < 1e-6 && (pb[1] - pa[1]).abs() < 1e-6, "{pa:?} {pb:?}");
    }

    #[test]
    fn a_survey_cloud_lands_on_the_terrain_of_the_same_survey() {
        let mut c = survey_tile(500_100.0, 5_400_000.0);
        let site = ddc_model::SiteProps {
            base: (500_000.0, 5_400_000.0, 90.0),
            north_deg: 90.0,
            ..Default::default()
        };
        join_survey(&mut c, &[], &site);
        // the terrain import turns (survey - base) by the north angle and drops the base height
        let p = c.r.place([500_100.0, 5_400_000.0, 100.0]);
        assert!(p[0].abs() < 1e-6 && (p[1] - 100.0).abs() < 1e-6 && (p[2] - 10.0).abs() < 1e-6, "{p:?}");
        // map units per project unit, as the terrain import divides: exact at the middle
        let mut c = survey_tile(501_000.0, 5_400_000.0);
        let site = ddc_model::SiteProps {
            base: (500_000.0, 5_400_000.0, 0.0),
            scale: 0.5,
            ..Default::default()
        };
        join_survey(&mut c, &[], &site);
        let p = c.r.place([501_005.25, 5_400_005.25, 100.0]);
        assert!((p[0] - 2010.5).abs() < 1e-6 && (p[1] - 10.5).abs() < 1e-6, "{p:?}");
    }

    #[test]
    fn a_survey_cloud_moved_by_hand_turns_about_the_point_it_brought_home() {
        let far = Cloud {
            origin: [500_000.0, 5_400_000.0, 100.0],
            pos: vec![[0.5, 0.5, 0.0]],
            ..Default::default()
        };
        add(Entry {
            r: PointCloudRef::new("far.las"),
            data: Arc::new(Data::new(far)),
        });
        add(entry(10, false));
        for i in [0, 1] {
            let mut r = clouds()[i].r.clone();
            r.offset = [-500_000.0, -5_400_000.0, -100.0];
            set_ref(i, r);
        }
        let (a, b) = (clouds()[0].r.clone(), clouds()[1].r.clone());
        assert_eq!(a.pivot, [500_000.0, 5_400_000.0, 0.0]);
        assert_eq!(b.pivot, [0.0; 3], "a cloud near the origin keeps its own");
        // the corner the move brought to the origin stays there whatever the rotation
        let mut r = a.clone();
        r.rotation_deg = 90.0;
        set_ref(0, r.clone());
        let p = r.place([500_000.0, 5_400_000.0, 100.0]);
        assert!(p[0].abs() < 1e-6 && p[1].abs() < 1e-6, "{p:?}");
        // a pivot already chosen is never replaced
        r.offset[0] += 10.0;
        set_ref(0, r);
        assert_eq!(clouds()[0].r.pivot, a.pivot);
    }

    #[test]
    fn closed_scanner_formats_are_explained_not_read() {
        assert_eq!(classify(std::path::Path::new("site.RCP")), Pick::Closed);
        assert_eq!(classify(std::path::Path::new("scan.rcs")), Pick::Closed);
        assert_eq!(classify(std::path::Path::new("scan.e57")), Pick::Read);
        assert_eq!(classify(std::path::Path::new("x.docx")), Pick::Unknown);
    }

    #[test]
    fn frame_is_reused_until_the_eye_moves_enough() {
        let _one = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = Shared {
            budget: 10_000,
            ..Default::default()
        };
        s.clouds.push(entry(30_000, true));
        let prev = SHARED.with(|c| c.borrow_mut().replace(s));
        let a = frame_for([105.0, 205.0, 10.0], None).unwrap();
        let b = frame_for([105.001, 205.0, 10.0], None).unwrap();
        assert_eq!(a.rev, b.rev);
        let c = frame_for([150.0, 205.0, 10.0], None).unwrap();
        assert_ne!(a.rev, c.rev);
        let d = frame_for([150.0, 205.0, 10.0], Some(([0.0; 3], [1.0; 3]))).unwrap();
        assert_ne!(c.rev, d.rev);
        SHARED.with(|c| *c.borrow_mut() = prev);
    }

    #[test]
    fn a_ray_picks_the_nearest_scan_point_and_the_floor_under_it() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        while !clouds().is_empty() {
            remove(0);
        }
        // a floor at z = 0.5 (10 x 10 m) and a wall x = 3 on it, every 5 cm
        let mut c = Cloud::default();
        for i in 0..=200 {
            for j in 0..=200 {
                c.pos.push([i as f32 * 0.05, j as f32 * 0.05, 0.5]);
            }
        }
        for j in 0..=200 {
            for k in 0..=60 {
                c.pos.push([3.0, j as f32 * 0.05, 0.5 + k as f32 * 0.05]);
            }
        }
        add(Entry {
            r: PointCloudRef::new("room.las"),
            data: Arc::new(Data::new(c)),
        });
        let down = [0.0, 0.0, -1.0];
        let p = ray_pick([1.02, 1.02, 10.0], down, (0.03, 0.0), &|_| true).unwrap();
        assert!((p[2] - 0.5).abs() < 1e-6 && (p[0] - 1.0).abs() < 0.03, "{p:?}");
        // along +x at 1 m the wall comes first; `keep` can drop it
        let w = ray_pick([0.5, 2.0, 1.0], [1.0, 0.0, 0.0], (0.03, 0.0), &|_| true).unwrap();
        assert!((w[0] - 3.0).abs() < 1e-6, "{w:?}");
        assert!(ray_pick([0.5, 2.0, 1.0], [1.0, 0.0, 0.0], (0.03, 0.0), &|q| q[0] < 2.0).is_none());
        assert!(face_at([1.0, 1.0, 0.5], 0.3).is_some_and(|f| f.is_horizontal(1.0)));
        assert!(face_at([3.0, 2.0, 1.5], 0.3).is_some_and(|f| f.is_vertical(1.0)));
        assert_eq!(floor_at([1.02, 1.02, 10.0], down, (0.03, 0.0)), Ok(0.5));
        assert_eq!(
            floor_at([0.5, 2.0, 1.0], [1.0, 0.0, 0.0], (0.03, 0.0)),
            Err("pointcloud.pick_not_floor")
        );
        assert_eq!(floor_at([50.0, 50.0, 10.0], down, (0.03, 0.0)), Err("pointcloud.pick_none"));
        // a cloud moved by its placement is picked where it is drawn
        let mut r = clouds()[0].r.clone();
        r.offset = [0.0, 0.0, 2.0];
        set_ref(0, r);
        assert_eq!(floor_at([1.02, 1.02, 10.0], down, (0.03, 0.0)), Ok(2.5));
        remove(0);
    }

    /// A deviation run that goes on until it is cancelled, 105,000 of 4,000,000 points in when
    /// this returns: a busy machine may start the thread long after the spawn.
    fn endless() -> Job<Heat> {
        let (tx, rx) = std::sync::mpsc::channel();
        let job = Job::spawn("job.title.pointcloud_dev", move |ctl| {
            ctl.phase("pointcloud.phase.measure", 0.0, 1.0);
            ctl.set_total(4_000_000);
            ctl.set(105_000);
            let _ = tx.send(());
            while !ctl.is_cancelled() {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(crate::jobs::CANCELLED.to_string())
        });
        rx.recv().expect("the run has started");
        job
    }

    /// `got` is `want` as stored (accessibility labels) or as painted, in either direction.
    fn is(got: &str, want: &str) -> bool {
        got == want || [false, true].iter().any(|r| got == ddc_ui::rtl::display_for(want, *r).as_ref())
    }

    /// A new app whose project the cloud list is bound to already: its first frame would
    /// otherwise take it for another project and drop the clouds and jobs set up before.
    fn bound_app(lang: ddc_ui::Lang) -> EditorApp {
        let mut app = crate::layout_contract::app_in(lang);
        store::frame(&mut app);
        reset_clouds();
        app
    }

    fn reset_clouds() {
        while !clouds().is_empty() {
            remove(0);
        }
        set_floor_pick(false);
    }

    /// A long job's counts, stage, time and Cancel, and the floor-pick hint, sit above the
    /// scrolled cloud settings: in sight at the window's own size, without scrolling.
    #[test]
    fn a_running_job_and_the_pick_hint_stay_above_the_scrolled_settings() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::Ar] {
            let mut app = bound_app(lang);
            add(entry(1000, true));
            add(entry(1000, false));
            app.pointcloud.open = true;
            app.pointcloud.measure = Some(endless());
            set_floor_pick(true);
            let p = crate::layout_contract::probe("mgr.pointcloud", |ctx| window(&mut app, ctx));
            let cat = &app.sh.cat;
            let inner = p.inner.expect("the window is drawn");
            let top = p.scrolls.iter().map(|v| v.top()).fold(f32::INFINITY, f32::min);
            assert!(top.is_finite(), "{lang:?}: two clouds' settings scroll");
            let cancel = cat.t("pointcloud.cancel");
            let c = p
                .controls
                .iter()
                .find(|c| is(&c.label, &cancel))
                .unwrap_or_else(|| panic!("{lang:?}: no Cancel"));
            assert!(
                !c.clipped_out && inner.contains_rect(c.rect) && c.rect.bottom() <= top + 0.5,
                "{lang:?}: Cancel at {:?} is not in sight above the scroll at {top}",
                c.rect
            );
            let hint = cat.t("pointcloud.pick_floor_hint");
            let (_, h) = p
                .spans
                .iter()
                .find(|(t, _)| is(t, &hint))
                .unwrap_or_else(|| panic!("{lang:?}: no pick hint"));
            assert!(inner.contains_rect(*h) && h.bottom() <= top + 0.5, "{lang:?}: hint at {h:?}");
            if lang == ddc_ui::Lang::En {
                let all = p.text.join(" | ");
                for want in [cat.t("pointcloud.phase.measure"), cat.tf("load.elapsed", &[("t", "")])] {
                    assert!(all.contains(&want), "{want} not in {all}");
                }
            }
            if let Some(j) = app.pointcloud.measure.as_ref() {
                j.cancel();
            }
            set_floor_pick(false);
        }
        reset_clouds();
    }

    /// A survey offset of -5,000,000 m shows whole in its field in every script direction,
    /// with the window at its own width.
    #[test]
    fn a_survey_offset_shows_whole_in_its_field() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for lang in [ddc_ui::Lang::En, ddc_ui::Lang::De, ddc_ui::Lang::Ar] {
            let mut app = bound_app(lang);
            let mut e = entry(100, false);
            e.r.offset = [-500_000.0, -5_000_000.0, 0.0];
            add(e);
            app.pointcloud.open = true;
            let p = crate::layout_contract::probe("mgr.pointcloud", |ctx| window(&mut app, ctx));
            let inner = p.inner.expect("the window is drawn");
            let nf = ddc_ui::widgets::NumberFormat::for_lang(lang);
            for v in [-500_000.0, -5_000_000.0] {
                let want = ddc_ui::widgets::field::format_number(v, 3, nf);
                let (_, t) = p
                    .spans
                    .iter()
                    .find(|(s, _)| is(s, &want))
                    .unwrap_or_else(|| panic!("{lang:?}: {want} not painted"));
                let area = |c: &&crate::layout_contract::Control| c.rect.intersect(*t).area();
                let f = p
                    .controls
                    .iter()
                    .filter(|c| c.rect.intersects(*t) && c.rect.height() < 60.0)
                    .max_by(|a, b| area(a).total_cmp(&area(b)))
                    .unwrap_or_else(|| panic!("{lang:?}: no field under {want}"));
                assert!(f.rect.contains_rect(*t), "{lang:?}: {want} {t:?} runs out of its field {:?}", f.rect);
                let (l, r) = (f.rect.left() >= inner.left() - 0.5, f.rect.right() <= inner.right() + 0.5);
                assert!(l && r, "{lang:?}: the field of {want} runs out of the window");
            }
        }
        reset_clouds();
    }

    /// Esc closes the window and leaves the run going, now in the status bar; Esc there stops
    /// it, and the window says so.
    #[test]
    fn esc_closes_the_window_and_the_run_goes_on_in_the_status_bar() {
        use crate::layout_contract::{driven_ctx, pass};
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = bound_app(ddc_ui::Lang::En);
        add(entry(100, false));
        app.pointcloud.open = true;
        app.pointcloud.measure = Some(endless());
        let (ctx, mut th) = driven_ctx();
        let id = egui::Id::new(("ddc.dialog", "mgr.pointcloud"));
        let esc = || egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        // the app's frame: the status bar's Esc first, then the window
        let frame = |a: &mut EditorApp, c: &egui::Context| {
            let _ = crate::shell::tasks_ui::frame(a, c, false);
            window(a, c);
        };
        for _ in 0..3 {
            pass(&ctx, &mut th, id, vec![], &mut |c: &egui::Context| frame(&mut app, c));
        }
        assert!(crate::shell::tasks_ui::current(&app).is_none(), "the open window shows the run");
        pass(&ctx, &mut th, id, vec![esc()], &mut |c: &egui::Context| frame(&mut app, c));
        assert!(!app.pointcloud.open, "Esc closes the window");
        let run = app.pointcloud.measure.as_ref().expect("the run goes on");
        assert!(!run.ctl.is_cancelled(), "Esc that closes the window does not stop the run");
        let v = crate::shell::tasks_ui::current(&app).expect("the status bar shows the run");
        assert_eq!((v.title, v.stage), ("job.title.pointcloud_dev", "pointcloud.phase.measure"));
        pass(&ctx, &mut th, id, vec![esc()], &mut |c: &egui::Context| frame(&mut app, c));
        for _ in 0..500 {
            if app.pointcloud.measure.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            pass(&ctx, &mut th, id, vec![], &mut |c: &egui::Context| frame(&mut app, c));
        }
        assert!(app.pointcloud.measure.is_none(), "the second Esc stops the run");
        assert_eq!(app.pointcloud.msg, Some(app.sh.cat.t("pointcloud.dev_cancelled")));
        assert_eq!(crate::jobs::take_end().map(|e| e.ended), Some(crate::jobs::Ended::Cancelled));
        reset_clouds();
    }

    /// A slab scanned from both sides: the ceiling below at 2.8 m, the floor above at 3.0 m.
    /// A click from above makes the floor's level, a click from below the ceiling's.
    #[test]
    fn a_floor_pick_on_a_slab_scanned_from_both_sides_takes_the_clicked_face() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_clouds();
        let mut c = Cloud::default();
        for i in 0..=120 {
            for j in 0..=120 {
                let (x, y) = (i as f32 * 0.05, j as f32 * 0.05);
                c.pos.push([x, y, 2.8]);
                c.pos.push([x, y, 3.0]);
            }
        }
        add(Entry {
            r: PointCloudRef::new("slab.e57"),
            data: Arc::new(Data::new(c)),
        });
        let (down, up) = ([0.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
        assert_eq!(floor_at([3.02, 3.02, 10.0], down, (0.03, 0.0)), Ok(3.0));
        assert_eq!(floor_at([3.02, 3.02, 1.0], up, (0.03, 0.0)), Ok(2.8));
        // a slant click from the room under it, as the 3D camera looks at the ceiling
        assert_eq!(floor_at([1.0, 1.0, 1.5], [0.6, 0.0, 0.8], (0.03, 0.0)), Ok(2.8));
        // a wall scanned every 5 cm is one layer, still no floor
        let wall: Vec<[f64; 3]> = (0..=60).map(|k| [0.0, 0.0, f64::from(k) * 0.05]).collect();
        assert_eq!(layer_of(wall.clone(), 1.0).len(), wall.len());
        let two = vec![[0.0, 0.0, 2.8], [0.1, 0.0, 2.8], [0.0, 0.0, 3.0], [0.1, 0.1, 3.0]];
        assert_eq!(layer_of(two, 3.0), vec![[0.0, 0.0, 3.0], [0.1, 0.1, 3.0]]);
        reset_clouds();
    }

    #[test]
    fn a_far_scan_is_drawn_and_picked_from_the_scene_zero() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        while !clouds().is_empty() {
            remove(0);
        }
        set_scene_z0(0.0);
        set_scene_xy([500_000.0, 5_500_000.0]);
        let mut c = ddc_io::pointcloud::Cloud::default();
        c.origin = [500_000.0, 5_500_000.0, 0.0];
        c.pos.push([1.25, 2.5, 0.5]);
        add(Entry { r: PointCloudRef::new("far.las"), data: Arc::new(Data::new(c)) });
        let f = frame_for([1.0, 2.0, 10.0], None).unwrap();
        assert_eq!(f.points[0].pos, [1.25, 2.5, 0.5]);
        assert_eq!(scene_to_abs([1.25, 2.5, 0.5]), [500_001.25, 5_500_002.5, 0.5]);
        assert_eq!(abs_to_scene([500_001.25, 5_500_002.5, 0.5]), [1.25, 2.5, 0.5]);
        remove(0);
        set_scene_xy([0.0, 0.0]);
    }

    /// The page cannot wait for its dialog: the chosen scan arrives later and is read all the same.
    #[test]
    fn a_scan_chosen_in_the_page_is_added() {
        let d = ddc_model::temp_dir().join(format!("ddc_pc_page_{}", ddc_model::process_id()));
        std::fs::create_dir_all(&d).unwrap();
        let file = d.join("room.xyz");
        std::fs::write(&file, "0 0 0\n1 0 0\n0 1 0\n0 0 1\n").unwrap();
        let mut a = crate::shell::EditorApp::new(crate::editor::Editor::start_project().unwrap(), None, "test".into());
        crate::web_files::play(true);
        crate::web_io::CHOICE.with(|c| *c.borrow_mut() = Some(vec![file]));
        let dlg = crate::file_pick::Dlg::new().add_filter("scan", &["xyz"]);
        dlg.pick_one(&mut a, |a, p| start(&mut a.pointcloud, p, &a.sh.cat));
        crate::web_files::play(false);
        assert_eq!(a.pointcloud.job.as_ref().map(|j| j.0.as_str()), Some("room.xyz"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
