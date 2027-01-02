// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Outlines of what goes along with a dragged selection: joined walls, carried beams, hosted
//! elements, and the pipes and ducts of a device or a run.

use ddc_model::{Along, CompHost, GoesWith, Model};
use ddc_render::glam::Vec3;
use egui::{Color32, Painter, Stroke};

use super::math::Cam;
use super::pick::{Cat, Target};
use super::xform;
use crate::editor::Editor;
use crate::scene_origin::SceneOrigin;

/// Followers worked out and drawn.
const MAX: usize = 400;

type Key = ((u64, u64), [u64; 3], Vec<Target>);

#[derive(Default)]
pub struct Followers {
    key: Option<Key>,
    with: Option<GoesWith>,
    at: Option<Vec3>,
    /// Times the model was asked.
    #[cfg(test)]
    pub(super) asked: usize,
    pub(super) list: Vec<(Target, Along)>,
    pub(super) runs: Vec<Vec<Vec3>>,
}

impl Followers {
    /// Asks the model once for a drag; a new shift `d` only places what it said.
    pub fn sync(&mut self, ed: &Editor, sel: &[Target], d: Vec3) {
        let o = ed.scene_origin();
        let key: Key = (ed.cache_key(), o.key(), sel.to_vec());
        if self.key.as_ref() != Some(&key) {
            self.key = Some(key);
            self.at = None;
            self.with = ed.model.goes_with(&xform::plan_targets(sel), MAX).ok();
            #[cfg(test)]
            {
                self.asked += 1;
            }
        }
        if self.at == Some(d) {
            return;
        }
        self.at = Some(d);
        let v = (f64::from(d.x), f64::from(d.y), f64::from(d.z));
        // a refused move takes nothing along
        let placed = self.with.as_ref().and_then(|w| w.at(v).ok()).unwrap_or_default();
        self.list = placed.into_iter().filter_map(|a| Some((scene_target(a.target)?, a))).collect();
        self.runs = runs(&ed.model, sel, v, o);
    }

    /// Followers over the limit, which have no outline.
    pub fn left(&self) -> usize {
        self.with.as_ref().map_or(0, |w| w.left)
    }

    pub fn draw(&self, painter: &Painter, cam: &Cam, bodies: &mut super::Bodies, scene: &super::Scene, o: SceneOrigin, c: Color32) {
        let s = Stroke::new(1.0, c);
        for (t, a) in &self.list {
            let Some(i) = bodies.of(*t) else { continue };
            let edges = &bodies.feature(i, scene).edges;
            let z = edges.iter().flatten().map(|p| p.z);
            let mid = (z.clone().fold(f32::INFINITY, f32::min) + z.fold(f32::NEG_INFINITY, f32::max)) / 2.0;
            super::paint::edges(painter, cam, edges, s, |p| place(a, o, mid, p));
        }
        for r in &self.runs {
            for q in r.windows(2) {
                super::paint::edges(painter, cam, &[[q[0], q[1]]], s, |p| p);
            }
        }
    }
}

/// Where the point `p` of follower `a` goes; its foot is what lies below `mid`.
pub(super) fn place(a: &Along, o: SceneOrigin, mid: f32, p: Vec3) -> Vec3 {
    let w = o.to_world(p);
    let (dx, dy) = a.shift((w[0], w[1]));
    let foot = if p.z < mid { a.foot } else { 0.0 };
    p + Vec3::new(dx as f32, dy as f32, (a.rise + foot) as f32)
}

fn scene_target(t: ddc_model::Target) -> Option<Target> {
    use ddc_model::Target as T;
    let ext = |kind: &str, id: i64| Some(Target::new(Cat::Ext(crate::editor::structx::code_of(kind)?), id));
    match t {
        T::Footing(i) => ext("footing", i),
        T::StripFooting(i) => ext("strip_footing", i),
        t => xform::from_modify(t),
    }
}

/// New paths of the runs joined to the free devices of `sel`, or to the one run it is.
fn runs(m: &Model, sel: &[Target], v: (f64, f64, f64), o: SceneOrigin) -> Vec<Vec<Vec3>> {
    if let [Target { cat: Cat::Mep, id, .. }] = *sel {
        let Ok(mut r) = m.mep_run(id) else { return vec![] };
        r.points.iter_mut().for_each(|q| *q = (q.0 + v.0, q.1 + v.1, q.2 + v.2));
        return crate::mep_follow::run_ghosts(m, id, &r, o).unwrap_or_default();
    }
    // a run between two devices that both move has no one path here
    let devices: Vec<i64> = sel.iter().filter(|t| t.cat == Cat::Comp).map(|t| t.id).collect();
    let [id] = devices[..] else { return vec![] };
    let Ok(mut s) = m.component(id) else { return vec![] };
    if s.host != CompHost::None || sel.iter().any(|t| t.cat == Cat::Mep) {
        return vec![];
    }
    s.at = (s.at.0 + v.0, s.at.1 + v.1, s.at.2 + v.2);
    crate::mep_follow::device_ghosts(m, id, &s, o).unwrap_or_default()
}
