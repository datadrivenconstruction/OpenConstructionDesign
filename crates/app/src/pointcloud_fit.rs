// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Working with the clouds: the level's plan slice (drawn in plan, snapped to by the wall tool),
//! floor heights for new levels, and the deviation of model elements from the scan.

use std::sync::{Arc, Mutex};

use ddc_geom::{v2, V2};
use ddc_io::pointcloud::analysis::{self, Mesh, Slice, SliceSnap};

use crate::editor::{Editor, Sel};
use crate::pointcloud::{clouds, Entry, Heat};

/// Plan slice: the band above the level's elevation, metres (a plan cut at about 1.2 m).
pub const BAND: (f64, f64) = (1.0, 1.4);
/// Plan slice: one point kept per square of this side, metres.
pub const SLICE_CELL: f64 = 0.02;
/// Plan slice: points kept at most.
pub const SLICE_MAX: usize = 400_000;
/// Points around the cursor spread less than this lie on one wall face, metres.
pub const FLAT: f64 = 0.01;
/// Deviation: points measured per run at most (evenly spread); the rest stay gray.
pub const MEASURE_MAX: usize = 4_000_000;
/// Deviation defaults: tolerance and the distance drawn fully red (also the reach), metres.
pub const TOL: f64 = 0.02;
pub const REACH: f64 = 0.10;

/// Project position of every point of a visible cloud.
fn project_points(e: &Entry) -> impl Iterator<Item = [f64; 3]> + '_ {
    let c = &e.data.cloud;
    (0..c.len()).map(move |i| e.r.place(c.world(i)))
}

fn visible() -> Vec<Entry> {
    clouds()
        .into_iter()
        .filter(|e| e.r.visible && !e.data.cloud.is_empty())
        .collect()
}

/// Elevation of the current level and of the next one up.
pub fn level_z(ed: &Editor) -> Option<f64> {
    ed.levels()
        .into_iter()
        .find(|l| l.0 == ed.level)
        .map(|l| l.2)
}

/// The band of the current level's plan slice.
pub fn band(ed: &Editor) -> Option<(f64, f64)> {
    level_z(ed).map(|z| (z + BAND.0, z + BAND.1))
}

type SliceKey = (u64, u64, u64);
static SLICE: Mutex<Option<(SliceKey, Arc<Slice>)>> = Mutex::new(None);

/// Plan slice of the visible clouds between `z0` and `z1` (cached until the clouds or the band
/// change); `None` with no visible cloud.
pub fn slice(z0: f64, z1: f64) -> Option<Arc<Slice>> {
    let vis = visible();
    if vis.is_empty() {
        return None;
    }
    let key = (crate::pointcloud::rev(), z0.to_bits(), z1.to_bits());
    let mut g = SLICE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((k, s)) = g.as_ref() {
        if *k == key {
            return Some(s.clone());
        }
    }
    let pts = vis.iter().flat_map(project_points);
    let s = Arc::new(Slice::new(pts, z0, z1, SLICE_CELL, SLICE_MAX));
    *g = Some((key, s.clone()));
    Some(s)
}

/// The slice the plan of the current level shows and snaps to; `None` when slices are off.
pub fn slice_for(ed: &Editor) -> Option<Arc<Slice>> {
    if !crate::pointcloud::slice_on() {
        return None;
    }
    let (z0, z1) = band(ed)?;
    slice(z0, z1).filter(|s| !s.pts.is_empty())
}

/// Plan snaps to the slice: a wall face fitted through the points near the cursor, else the
/// nearest point.
pub fn plan_snaps(s: &Slice, p: V2, r: f64) -> Vec<crate::snap::Snap> {
    use crate::snap::{Snap, SnapKind};
    match s.snap([p.x, p.y], r, FLAT) {
        Some(SliceSnap::Face { at, .. }) => vec![Snap {
            p: v2(at[0], at[1]),
            kind: SnapKind::WallFace,
        }],
        Some(SliceSnap::Point(q)) => vec![Snap {
            p: v2(q[0], q[1]),
            kind: SnapKind::Nearest,
        }],
        None => vec![],
    }
}

/// Plan points of the slice inside the view `[lo, hi]`, at most `max` of them, evenly picked.
pub fn slice_in_view(s: &Slice, lo: V2, hi: V2, max: usize) -> Vec<V2> {
    let inside: Vec<&[f64; 2]> = s
        .pts
        .iter()
        .filter(|p| p[0] >= lo.x && p[0] <= hi.x && p[1] >= lo.y && p[1] <= hi.y)
        .collect();
    let step = inside.len().div_ceil(max.max(1)).max(1);
    inside
        .into_iter()
        .step_by(step)
        .map(|p| v2(p[0], p[1]))
        .collect()
}

static FLOORS: Mutex<Option<(u64, Arc<Vec<f64>>)>> = Mutex::new(None);

/// Heights of floors and ceilings in the visible clouds (project metres), cached by revision.
pub fn floors() -> Arc<Vec<f64>> {
    let rev = crate::pointcloud::rev();
    let mut g = FLOORS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((r, f)) = g.as_ref() {
        if *r == rev {
            return f.clone();
        }
    }
    let vis = visible();
    let z = vis.iter().flat_map(project_points).map(|p| p[2]);
    let f = Arc::new(analysis::floor_heights(z, 0.05, 0.03));
    *g = Some((rev, f.clone()));
    f
}

/// Floor heights no level is at yet (within 5 cm).
pub fn new_floors(ed: &Editor) -> Vec<f64> {
    let lv = ed.levels();
    floors()
        .iter()
        .copied()
        .filter(|z| !lv.iter().any(|l| (l.2 - z).abs() < 0.05))
        .collect()
}

/// Triangles of the elements in `sels` (every element when empty) in project metres, and how
/// many elements gave some.
pub fn triangles(ed: &mut Editor, sels: &[Sel]) -> (Vec<[[f64; 3]; 3]>, usize) {
    let scene = ed.scene_all();
    let mut tris = vec![];
    let mut els = std::collections::HashSet::new();
    for m in &scene.meshes {
        let s = ed.sel_of_element(m.element);
        if !sels.is_empty() && !s.is_some_and(|s| sels.contains(&s)) {
            continue;
        }
        let p = |i: u32| {
            let v = m.positions[i as usize];
            [f64::from(v[0]), f64::from(v[1]), f64::from(v[2])]
        };
        let before = tris.len();
        tris.extend(m.triangles.iter().map(|t| [p(t[0]), p(t[1]), p(t[2])]));
        if tris.len() > before {
            els.insert(m.element);
        }
    }
    (tris, els.len())
}

/// Distances of the points of `clouds` near the triangles, up to `reach`; `keep_going` is asked
/// between chunks (false stops with `None`), `step` reports (done, total).
pub fn measure(
    tris: Vec<[[f64; 3]; 3]>,
    elements: usize,
    clouds: &[Entry],
    tol: f64,
    reach: f64,
    step: &mut dyn FnMut(u64, u64) -> bool,
) -> Option<Heat> {
    let reach = reach.max(tol).max(1e-3);
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for t in &tris {
        for p in t {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k] - reach);
                hi[k] = hi[k].max(p[k] + reach);
            }
        }
    }
    let mesh = Mesh::new(tris, reach);
    let total: usize = clouds.iter().map(|e| e.data.cloud.len()).sum();
    let stride = total.div_ceil(MEASURE_MAX).max(1);
    let mut done = 0u64;
    let mut per = vec![];
    let mut all = vec![];
    for e in clouds {
        let c = &e.data.cloud;
        let mut d = vec![f32::NAN; c.len()];
        for i in (0..c.len()).step_by(stride) {
            if done % 65_536 == 0 && !step(done, total.div_ceil(stride) as u64) {
                return None;
            }
            done += 1;
            let p = e.r.place(c.world(i));
            if (0..3).any(|k| p[k] < lo[k] || p[k] > hi[k]) || mesh.is_empty() {
                continue;
            }
            if let Some(v) = mesh.distance(p) {
                d[i] = v as f32;
                all.push(v as f32);
            }
        }
        per.push((e.data.clone(), Arc::new(d)));
    }
    Some(Heat {
        per,
        tol: tol as f32,
        max: reach as f32,
        stats: analysis::stats(&all, tol),
        elements,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pointcloud::{add, remove, Data};
    use ddc_io::pointcloud::{Cloud, PointCloudRef};

    use crate::pointcloud::TEST_LOCK as ONE;

    /// A wall face x = 0 (y 0..4, z 0..3) sampled every 5 cm, with `dx` added to x.
    fn wall(dx: f32) -> Entry {
        let mut c = Cloud::default();
        for j in 0..=80 {
            for k in 0..=60 {
                c.pos.push([dx, j as f32 * 0.05, k as f32 * 0.05]);
            }
        }
        Entry {
            r: PointCloudRef::new("wall.e57"),
            data: Arc::new(Data::new(c)),
        }
    }

    fn clear() {
        while !clouds().is_empty() {
            remove(0);
        }
        crate::pointcloud::set_heat(None);
        crate::pointcloud::set_slice_on(true);
    }

    #[test]
    fn the_level_slice_is_cached_and_follows_the_clouds() {
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        assert!(slice(1.0, 1.4).is_none(), "no cloud, no slice");
        add(wall(0.0));
        let a = slice(1.0, 1.4).unwrap();
        assert!(!a.pts.is_empty() && a.pts.iter().all(|p| p[0].abs() < 1e-9));
        assert!(Arc::ptr_eq(&a, &slice(1.0, 1.4).unwrap()), "cached");
        let mut r = clouds()[0].r.clone();
        r.offset = [2.0, 0.0, 0.0];
        crate::pointcloud::set_ref(0, r);
        let b = slice(1.0, 1.4).unwrap();
        assert!(
            b.pts.iter().all(|p| (p[0] - 2.0).abs() < 1e-6),
            "placement moves the slice"
        );
        let mut r = clouds()[0].r.clone();
        r.visible = false;
        crate::pointcloud::set_ref(0, r);
        assert!(slice(1.0, 1.4).is_none(), "a hidden cloud is not sliced");
        clear();
    }

    #[test]
    fn plan_snaps_give_the_wall_face_then_nothing() {
        let s = Slice::new(
            project_points(&wall(0.0)).collect::<Vec<_>>().into_iter(),
            1.0,
            1.4,
            SLICE_CELL,
            SLICE_MAX,
        );
        let hits = plan_snaps(&s, v2(0.06, 2.013), 0.15);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, crate::snap::SnapKind::WallFace);
        assert!(
            hits[0].p.x.abs() < 1e-6 && (hits[0].p.y - 2.013).abs() < 1e-6,
            "{:?}",
            hits[0].p
        );
        assert!(plan_snaps(&s, v2(1.0, 2.0), 0.15).is_empty());
        let few = slice_in_view(&s, v2(-1.0, -1.0), v2(1.0, 5.0), 10);
        assert!(!few.is_empty() && few.len() <= 10);
        assert!(slice_in_view(&s, v2(3.0, 3.0), v2(4.0, 4.0), 10).is_empty());
    }

    #[test]
    fn floors_come_from_the_visible_clouds() {
        let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        assert!(floors().is_empty());
        let mut c = Cloud::default();
        for i in 0..40 {
            for j in 0..40 {
                c.pos.push([i as f32 * 0.1, j as f32 * 0.1, 0.0]);
                c.pos.push([i as f32 * 0.1, j as f32 * 0.1, 3.2]);
            }
        }
        add(Entry {
            r: PointCloudRef::new("f.las"),
            data: Arc::new(Data::new(c)),
        });
        let f = floors();
        assert_eq!(f.len(), 2, "{f:?}");
        assert!(f[0].abs() < 1e-6 && (f[1] - 3.2).abs() < 1e-5);
        clear();
    }

    #[test]
    fn deviation_measures_points_near_the_elements_only() {
        let a = [0.0, 0.0, 0.0];
        let tris = vec![
            [a, [0.0, 4.0, 0.0], [0.0, 4.0, 3.0]],
            [a, [0.0, 4.0, 3.0], [0.0, 0.0, 3.0]],
        ];
        // a scan 1 cm off the face, and one 50 cm off (beyond the reach)
        let near = wall(0.01);
        let far = wall(0.5);
        let mut calls = 0;
        let h = measure(
            tris.clone(),
            1,
            &[near.clone(), far.clone()],
            TOL,
            REACH,
            &mut |_, _| {
                calls += 1;
                true
            },
        )
        .unwrap();
        assert!(calls > 0, "progress is reported");
        assert_eq!(h.stats.n, near.data.cloud.len());
        assert_eq!(h.stats.within, h.stats.n);
        assert!((h.stats.max - 0.01).abs() < 1e-6 && h.elements == 1);
        assert!(
            h.per[1].1.iter().all(|d| d.is_nan()),
            "too far: not measured"
        );
        // cancelled
        assert!(measure(tris, 1, &[near], TOL, REACH, &mut |_, _| false).is_none());
    }
}
