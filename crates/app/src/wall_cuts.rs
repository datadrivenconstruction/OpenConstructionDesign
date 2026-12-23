// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Cut wall bodies of a level, kept by their full geometric input: the storeys of a typical
//! floor give the same walls, openings and level-relative cutters, so their join and cut run
//! once. The key is the exact input text (floats print round-trip), never a lossy hash.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ddc_geom::cut::{check_cutter, cut_walls, CutError, Cuts, Cutter, Filler};
use ddc_geom::layered::{join_with, layer_footprints, plain_pieces, JoinPrefs, Opening, Strip};
use ddc_geom::{Profile, Tol};

/// Inputs kept at most; a new one past this clears the store.
const KEEP: usize = 64;

/// Joined footprints, node fillers and the cut of one level's walls.
pub struct WallCut {
    pub fps: Vec<Vec<Vec<Profile>>>,
    pub fillers: Vec<Filler>,
    pub cut: Cuts,
    /// Walls whose joined outline failed and are drawn without joins, with the reason.
    pub uncut: Vec<(usize, String)>,
}

pub struct WallCuts {
    /// Off: every call computes from all cutters (the reference the cache is checked against).
    pub on: bool,
    map: Mutex<HashMap<String, Arc<WallCut>>>,
}

impl Default for WallCuts {
    fn default() -> Self {
        WallCuts {
            on: true,
            map: Mutex::new(HashMap::new()),
        }
    }
}

impl WallCuts {
    /// The cut of `strips`; cutters that cannot reach a wall or filler in height are dropped
    /// first, as the cut itself ignores them, so a storey's key does not see far levels.
    pub fn get(
        &self,
        strips: &[Strip],
        prefs: &[JoinPrefs],
        ops: &[Vec<Opening>],
        slabs: Vec<Cutter>,
        height: f64,
        tol: Tol,
    ) -> Arc<WallCut> {
        if !self.on {
            return Arc::new(compute(strips, prefs, ops, &slabs, vec![], tol));
        }
        let (slabs, bad) = reaching(strips, slabs, height, tol);
        let key = format!("{strips:?}|{prefs:?}|{ops:?}|{slabs:?}|{bad:?}|{height:?}");
        let store = || self.map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = store().get(&key) {
            return c.clone();
        }
        // unlocked: a worker building storeys shares the store with the window
        let c = Arc::new(compute(strips, prefs, ops, &slabs, bad, tol));
        let mut map = store();
        if map.len() >= KEEP {
            map.clear();
        }
        map.insert(key, c.clone());
        c
    }
}

/// Valid cutters whose height range overlaps some wall or filler by more than `tol`, the test
/// `cut_prism` applies, and the invalid ones as the cut reports them: by their index in all
/// of `slabs`, wherever they stand.
fn reaching(
    strips: &[Strip],
    slabs: Vec<Cutter>,
    height: f64,
    tol: Tol,
) -> (Vec<Cutter>, Vec<CutError>) {
    let lo = strips.iter().map(|s| s.base).fold(0.0_f64, f64::min);
    let hi = strips.iter().map(|s| s.base + s.height).fold(height, f64::max);
    let all = !(lo.is_finite() && hi.is_finite());
    let mut bad = vec![];
    let mut kept = vec![];
    for (k, c) in slabs.into_iter().enumerate() {
        match check_cutter(k, &c) {
            Err(e) => bad.push(e),
            Ok(()) if all || c.z1 > lo + tol.length && c.z0 < hi - tol.length => kept.push(c),
            Ok(()) => {}
        }
    }
    (kept, bad)
}

/// `bad`: the invalid cutters taken out before, reported first as the cut reports its own.
fn compute(
    strips: &[Strip],
    prefs: &[JoinPrefs],
    ops: &[Vec<Opening>],
    slabs: &[Cutter],
    bad: Vec<CutError>,
    tol: Tol,
) -> WallCut {
    let joined = join_with(strips, prefs, tol).ok();
    let mut uncut = vec![];
    let fps: Vec<Vec<Vec<Profile>>> = strips
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let plain = plain_pieces(s);
            let pieces = joined.as_ref().map_or(&plain, |j| &j.pieces[i]);
            layer_footprints(s, pieces, i, tol).unwrap_or_else(|e| {
                // never nothing: the wall as drawn, without joins
                uncut.push((i, e.to_string()));
                layer_footprints(s, &plain, i, tol).unwrap_or_default()
            })
        })
        .collect();
    // a node filler stands as high as the wall that owns it, as in the quantities
    let fillers: Vec<Filler> = joined
        .as_ref()
        .map(|j| {
            j.fillers
                .iter()
                .zip(&j.filler_owners)
                .map(|(f, &(w, _))| Filler {
                    ring: f.clone(),
                    zb: strips[w].base,
                    zt: strips[w].base + strips[w].height,
                })
                .collect()
        })
        .unwrap_or_default();
    let mut cut = cut_walls(strips, &fps, ops, slabs, &fillers, tol);
    if !bad.is_empty() {
        cut.skipped.splice(0..0, bad);
    }
    WallCut { fps, fillers, cut, uncut }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_geom::layered::Layer;
    use ddc_geom::v2;

    fn wall(x0: f64, x1: f64) -> Strip {
        Strip {
            a: v2(x0, 0.0),
            b: v2(x1, 0.0),
            layers: vec![Layer::new(0.2)],
            offset0: -0.1,
            base: 0.0,
            height: 3.0,
        }
    }

    fn slab(z0: f64, z1: f64) -> Cutter {
        Cutter {
            ring: vec![v2(-1.0, -1.0), v2(5.0, -1.0), v2(5.0, 1.0), v2(-1.0, 1.0)],
            holes: vec![],
            z0,
            z1,
        }
    }

    /// A broken cutter on a far level, one far valid and one that cuts: the shared cut reports
    /// the same issues by the same indices and gives the same bodies as the full one.
    #[test]
    fn a_far_broken_cutter_is_reported_as_the_full_cut_reports_it() {
        let strips = [wall(0.0, 4.0)];
        let prefs: Vec<JoinPrefs> = vec![[None, None]];
        let ops = vec![vec![Opening {
            along: 1.0,
            width: 0.9,
            sill: 0.0,
            height: 2.1,
        }]];
        let mut broken = slab(-9.0, -8.8);
        broken.ring.truncate(2);
        let slabs = vec![slab(-6.2, -6.0), broken, slab(2.8, 3.0), slab(4.0, 3.5)];
        let tol = Tol::default();
        let run = |on: bool| {
            let w = WallCuts {
                on,
                ..Default::default()
            };
            let c = w.get(&strips, &prefs, &ops, slabs.clone(), 3.0, tol);
            (format!("{:?}", c.cut.skipped), format!("{:?}", c.cut.walls))
        };
        let (full, shared) = (run(false), run(true));
        assert!(full.0.contains("BadCutter { cutter: 1 }"), "{}", full.0);
        assert!(full.0.contains("BadCutter { cutter: 3 }"), "{}", full.0);
        assert_eq!(shared, full);
    }

    /// Three parapets meeting on a raised base: the node filler stands with them, not as a post
    /// of the level's height from the floor.
    #[test]
    fn a_node_filler_is_as_high_as_its_walls() {
        let low = |x: f64, y: f64| Strip {
            a: v2(0.0, 0.0),
            b: v2(x, y),
            base: 0.5,
            height: 1.1,
            ..wall(0.0, 1.0)
        };
        let strips = [low(4.0, 0.0), low(-3.0, 3.0), low(-3.0, -3.0)];
        let ops = vec![vec![]; 3];
        let c = WallCuts::default().get(&strips, &[], &ops, vec![], 3.0, Tol::default());
        assert_eq!(c.fillers.len(), 1);
        let f = &c.fillers[0];
        assert!((f.zb - 0.5).abs() < 1e-12 && (f.zt - 1.6).abs() < 1e-12, "{} {}", f.zb, f.zt);
        let body = c.cut.fillers[0].as_ref().unwrap();
        assert!(body.mesh.positions.iter().all(|p| p.z > 0.5 - 1e-9 && p.z < 1.6 + 1e-9));
    }

    /// A wall whose joined outline fails is drawn without joins, never left out.
    #[test]
    fn a_wall_whose_joint_fails_is_still_drawn() {
        let host = wall(0.0, 10.0);
        let stub = Strip {
            a: v2(5.0, 0.0),
            b: v2(5.0, 0.1),
            ..wall(0.0, 1.0)
        };
        let free = ddc_geom::wall_edit::EndPrefs {
            kind: ddc_geom::wall_edit::JoinKind::Butt,
            allowed: false,
        };
        let prefs: Vec<JoinPrefs> = vec![[None, None], [None, Some(free)]];
        let ops = vec![vec![]; 2];
        let c = WallCuts::default().get(&[host, stub], &prefs, &ops, vec![], 3.0, Tol::default());
        assert!(c.fps[1].iter().any(|l| !l.is_empty()), "{:?}", c.fps[1]);
    }
}
