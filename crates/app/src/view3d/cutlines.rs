// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Lines of the section cut built from the placed fills: a strong contour per element, thin
//! ones between its layers and the material hatch of the 2D sections in model scale.

use ddc_model::drawq::{HatchFamily, HatchPattern};
use ddc_render::caps;
use ddc_render::cutlines::CutLine;
use ddc_render::glam::Vec3;
use ddc_render::style::TAG_CAP;
use ddc_render::SceneMesh;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Line widths relative to the cut contour.
pub(crate) const STRONG: f32 = 1.0;
pub(crate) const THIN: f32 = 0.45;
const HATCH: f32 = 0.4;
/// One 2D hatch step (3 mm on paper) at 1:20, metres.
const STEP: f64 = 0.06;
/// Scale denominator that gives a paper pattern of the library the same density.
const PAPER_DENOM: f64 = 20.0;
/// Hatch segments of a whole view; beyond it the further fills stay plain.
const MAX_HATCH: usize = 200_000;

/// Lines with the source index of their fill (for its category).
pub(crate) type Lines = Vec<(usize, Arc<Vec<CutLine>>)>;

struct Entry {
    /// Kept alive: the key holds their addresses.
    sources: Vec<Arc<SceneMesh>>,
    /// `None` until built: a fill that moves under the pointer gets outlines only.
    hatch: Option<Arc<Vec<CutLine>>>,
    thin: Arc<Vec<CutLine>>,
    strong: Arc<Vec<CutLine>>,
}

#[derive(Default)]
pub(crate) struct Cache {
    entries: HashMap<Vec<usize>, Entry>,
    /// Some shown fill still waits for its hatch.
    pub(crate) bare: bool,
    /// Fill groups hatched so far.
    pub(crate) hatched: usize,
}

/// The families of a 2D hatch kind (`MATERIAL_HATCHES`) as metres on the model, and the
/// denominator to stroke them with.
fn pattern(kind: &str) -> Option<(HatchPattern, f64)> {
    if let Some(name) = kind.strip_prefix("lib:") {
        let p = crate::range_layer::lib_hatch(name)?;
        let denom = if p.model { 1.0 } else { PAPER_DENOM };
        return Some((p, denom));
    }
    let fam = |angle: f64, k: f64| HatchFamily {
        angle,
        origin: (0.0, 0.0),
        shift: 0.0,
        spacing: STEP * k,
        dashes: vec![],
    };
    let dots = |k: f64| HatchFamily {
        dashes: vec![0.12 * STEP * k, 0.88 * STEP * k],
        ..fam(0.0, k)
    };
    // the screen of the 2D view points down: its +45 degrees is 135 here
    let families = match kind {
        "diagonal" => vec![fam(135.0, 1.0)],
        "back_diagonal" => vec![fam(45.0, 1.4)],
        "cross" => vec![fam(45.0, 1.5), fam(135.0, 1.5)],
        "steel" => vec![fam(135.0, 0.45)],
        "glass" => vec![fam(135.0, 2.0)],
        "water" => vec![fam(0.0, 1.0)],
        "stone" => vec![fam(0.0, 1.3), fam(90.0, 1.6)],
        "earth" => vec![fam(135.0, 1.0), dots(1.5)],
        "stipple" => vec![dots(1.4)],
        "dots" => vec![dots(1.0)],
        _ => return None,
    };
    let p = HatchPattern {
        name: kind.into(),
        families,
        model: true,
    };
    Some((p, 1.0))
}

fn line(a: [f32; 3], b: [f32; 3], width: f32, step: [f32; 3], element: u32) -> CutLine {
    CutLine {
        a,
        width,
        b,
        step,
        element,
        tag: TAG_CAP,
    }
}

/// Hatch of one planar fill, anchored at the world origin so neighbours and a moved face agree.
fn hatch(m: &SceneMesh, kind: &str, out: &mut Vec<CutLine>) {
    let Some((pat, denom)) = pattern(kind) else {
        return;
    };
    let at = |i: u32| Vec3::from(m.positions[i as usize]);
    let Some((mut n, o)) = m.triangles.iter().find_map(|t| {
        let n = (at(t[1]) - at(t[0])).cross(at(t[2]) - at(t[0]));
        (n.length_squared() > 0.0).then(|| (n.normalize(), at(t[0])))
    }) else {
        return;
    };
    if n.max_element() < -n.min_element() {
        n = -n;
    }
    // level cuts read as a plan, upright ones keep "up" up
    let u = if n.z.abs() > 0.9 {
        (Vec3::X - n * n.x).normalize()
    } else {
        Vec3::Z.cross(n).normalize()
    };
    let v = n.cross(u);
    let rings: Vec<Vec<(f64, f64)>> = m
        .triangles
        .iter()
        .map(|t| {
            t.map(|i| (f64::from(at(i).dot(u)), f64::from(at(i).dot(v))))
                .to_vec()
        })
        .collect();
    let base = n * n.dot(o);
    let lift = |p: (f64, f64)| base + u * p.0 as f32 + v * p.1 as f32;
    for f in &pat.families {
        let one = HatchPattern {
            name: pat.name.clone(),
            families: vec![f.clone()],
            model: pat.model,
        };
        let Ok(segs) = one.strokes(&rings, denom) else {
            continue;
        };
        let k = if pat.model { 1.0 } else { denom / 1000.0 };
        let (s, c) = f.angle.to_radians().sin_cos();
        let gap = f.spacing * k;
        let step = (u * (-s * gap) as f32 + v * (c * gap) as f32).to_array();
        out.extend(segs.into_iter().map(|(a, b)| {
            line(
                lift(a).to_array(),
                lift(b).to_array(),
                HATCH,
                step,
                m.element,
            )
        }));
    }
}

fn contour(m: &SceneMesh, positions: &[[f32; 3]], tris: &[[u32; 3]], width: f32) -> Vec<CutLine> {
    caps::outline(positions, tris)
        .into_iter()
        .map(|[a, b]| line(a, b, width, [0.0; 3], m.element))
        .collect()
}

fn hatch_of(meshes: &[Arc<SceneMesh>], kinds: &HashMap<(u32, u32), String>) -> Vec<CutLine> {
    let mut lines = vec![];
    for m in meshes {
        if let Some(k) = kinds.get(&(m.element, m.tag)) {
            hatch(m, k, &mut lines);
        }
    }
    lines
}

fn entry(meshes: &[Arc<SceneMesh>], kinds: &HashMap<(u32, u32), String>) -> Entry {
    let mut all = (vec![], vec![]);
    let mut thin = vec![];
    for m in meshes {
        let base = all.0.len() as u32;
        all.0.extend_from_slice(&m.positions);
        all.1
            .extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
        if meshes.len() > 1 {
            thin.extend(contour(m, &m.positions, &m.triangles, THIN));
        }
    }
    let strong = contour(&meshes[0], &all.0, &all.1, STRONG);
    Entry {
        sources: meshes.to_vec(),
        hatch: None,
        thin: Arc::new(thin),
        strong: Arc::new(strong),
    }
}

impl Cache {
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.bare = false;
    }

    /// The lines of the placed fills: all hatch, then thin contours, then strong ones. Fills
    /// that are the same meshes as before keep their lines. Without `hatched`, new fills get
    /// outlines only.
    pub(crate) fn build(
        &mut self,
        fills: &[(usize, Arc<SceneMesh>)],
        kinds: &HashMap<(u32, u32), String>,
        hatched: bool,
    ) -> Lines {
        let mut by_element: BTreeMap<u32, (usize, Vec<Arc<SceneMesh>>)> = BTreeMap::new();
        for (src, m) in fills {
            let e = by_element.entry(m.element).or_insert((*src, vec![]));
            e.1.push(m.clone());
        }
        let mut old = std::mem::take(&mut self.entries);
        self.bare = false;
        let (mut hatches, mut thin, mut strong) = (vec![], vec![], vec![]);
        let mut left = MAX_HATCH;
        for (src, meshes) in by_element.into_values() {
            let key: Vec<usize> = meshes.iter().map(|m| Arc::as_ptr(m) as usize).collect();
            let mut e = old
                .remove(&key)
                .filter(|e| e.sources.len() == meshes.len())
                .unwrap_or_else(|| entry(&meshes, kinds));
            if hatched && e.hatch.is_none() {
                e.hatch = Some(Arc::new(hatch_of(&meshes, kinds)));
                self.hatched += 1;
            }
            match &e.hatch {
                Some(h) if h.len() <= left && !h.is_empty() => {
                    left -= h.len();
                    hatches.push((src, h.clone()));
                }
                Some(_) => {}
                None => self.bare = true,
            }
            if !e.thin.is_empty() {
                thin.push((src, e.thin.clone()));
            }
            strong.push((src, e.strong.clone()));
            self.entries.insert(key, e);
        }
        hatches.into_iter().chain(thin).chain(strong).collect()
    }
}
