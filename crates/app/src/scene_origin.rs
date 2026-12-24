// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The 3D scene is f32 and holds positions relative to one origin per model. World coordinates
//! stay f64: the origin is subtracted before the cast and added back after it.

use crate::editor::Editor;
use ddc_render::glam::Vec3;

/// Largest |x| or |y| of the model centre that keeps the world frame, metres.
const NEAR: f64 = 8_000.0;
/// An origin away from zero is kept while the centre stays this close to it, metres.
const MOVE: f64 = 10_000.0;
/// A new origin is a whole multiple of this, metres.
const GRID: f64 = 1_000.0;

/// World point of the scene's zero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SceneOrigin {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl SceneOrigin {
    pub fn to_scene(self, p: [f64; 3]) -> Vec3 {
        Vec3::new((p[0] - self.x) as f32, (p[1] - self.y) as f32, (p[2] - self.z) as f32)
    }

    /// A plan point of the world in the scene, `z` already a scene height.
    pub fn at(self, x: f64, y: f64, z: f32) -> Vec3 {
        Vec3::new((x - self.x) as f32, (y - self.y) as f32, z)
    }

    /// Level height only, plan origin at zero: for callers whose plan coordinates are the model's.
    pub fn level(z: f64) -> SceneOrigin {
        SceneOrigin { x: 0.0, y: 0.0, z }
    }

    pub fn to_world(self, p: Vec3) -> [f64; 3] {
        [f64::from(p.x) + self.x, f64::from(p.y) + self.y, f64::from(p.z) + self.z]
    }

    /// The origin for a model whose plan centre is `centre`, with `self` in use now. It moves
    /// seldom, because every move rebuilds the whole scene.
    pub fn follow(self, centre: [f64; 2]) -> SceneOrigin {
        let [cx, cy] = centre;
        if !(cx.is_finite() && cy.is_finite()) {
            return self;
        }
        let far = cx.abs().max(cy.abs());
        let keeps = if self.x == 0.0 && self.y == 0.0 {
            far <= NEAR
        } else {
            (cx - self.x).abs().max((cy - self.y).abs()) <= MOVE
        };
        if keeps {
            return self;
        }
        // + 0.0 turns -0.0 into 0.0, so equal origins have equal keys
        let snap = |c: f64| if far <= NEAR { 0.0 } else { (c / GRID).round() * GRID + 0.0 };
        SceneOrigin { x: snap(cx), y: snap(cy), z: self.z }
    }

    /// Where `new` lies from `self`, in the scene: what scene positions kept across the change lose.
    pub fn moved(self, new: SceneOrigin) -> Vec3 {
        Vec3::new((new.x - self.x) as f32, (new.y - self.y) as f32, (new.z - self.z) as f32)
    }

    /// A plan point in the scene's x, y, still f64.
    pub fn plan(&self, p: (f64, f64)) -> (f64, f64) {
        (p.0 - self.x, p.1 - self.y)
    }

    /// The part of a cache key: scene data built for another origin must not be reused.
    pub fn key(self) -> [u64; 3] {
        [self.x.to_bits(), self.y.to_bits(), self.z.to_bits()]
    }
}

/// Plan coordinates of every storey, by table: x and y in turn.
const COLUMNS: [(&str, &str); 22] = [
    ("wall", "ax,ay,bx,by"),
    ("curtain_wall", "ax,ay,bx,by"),
    ("beam", "ax,ay,bx,by"),
    ("brace", "ax,ay,bx,by"),
    ("truss", "ax,ay,bx,by"),
    ("grid", "ax,ay,bx,by"),
    ("strip_footing", "ax,ay,bx,by"),
    ("col", "x,y"),
    ("comp", "x,y"),
    ("stair", "x,y"),
    ("iso_footing", "x,y"),
    ("topo_point", "x,y"),
    ("slab_vertex", "x,y"),
    ("ceiling_vertex", "x,y"),
    ("roof_vertex", "x,y"),
    ("railing_vertex", "x,y"),
    ("shaft_vertex", "x,y"),
    ("beam_system_vertex", "x,y"),
    ("raft_vertex", "x,y"),
    ("room", "px,py"),
    ("comp_qty", "x0,y0,x1,y1"),
    ("solid_qty", "x0,y0,x1,y1"),
];

/// Every plan x and y the model places, all storeys: one entry per row and end.
fn plan_values(model: &ddc_model::Model) -> [Vec<f64>; 2] {
    let db = model.sql();
    let mut out = [Vec::new(), Vec::new()];
    let mut add = |axis: usize, v: f64| {
        if v.is_finite() {
            out[axis].push(v);
        }
    };
    for (table, columns) in COLUMNS {
        let Ok(mut st) = db.prepare(&format!("SELECT {columns} FROM {table}")) else { continue };
        let n = st.column_count();
        let Ok(mut rows) = st.query([]) else { continue };
        while let Ok(Some(r)) = rows.next() {
            for i in 0..n {
                if let Ok(Some(v)) = r.get::<_, Option<f64>>(i) {
                    add(i % 2, v);
                }
            }
        }
    }
    // pipe and duct runs "x y z;x y z" and imported meshes: one vertex is enough, a body is small
    // beside the distances that matter here
    if let Ok(mut st) = db.prepare("SELECT points FROM mep_run") {
        if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) {
            for points in rows.flatten() {
                let first = points.split(';').next().unwrap_or_default();
                for (axis, v) in first.split_whitespace().take(2).enumerate() {
                    if let Some(v) = ddc_model::parse_invariant(v) {
                        add(axis, v);
                    }
                }
            }
        };
    }
    mesh_vertices(db, |x, y| {
        add(0, x);
        add(1, y);
    });
    out
}

/// The first vertex of every imported mesh. Incremental blob I/O: a query, even with `substr`,
/// loads each whole blob, seconds for a large model, and this runs on every reload.
fn mesh_vertices(db: &rusqlite::Connection, mut add: impl FnMut(f64, f64)) {
    let Ok(mut st) = db.prepare("SELECT id FROM mesh") else { return };
    let Ok(ids) = st.query_map([], |r| r.get::<_, i64>(0)) else { return };
    let mut blob: Option<rusqlite::blob::Blob<'_>> = None;
    for id in ids.flatten() {
        let open = match blob.as_mut() {
            Some(b) => b.reopen(id).is_ok(),
            None => {
                blob = db.blob_open("main", "mesh", "positions", id, true).ok();
                blob.is_some()
            }
        };
        let mut head = [0u8; 16];
        match blob.as_mut() {
            Some(b) if open && b.read_at_exact(&mut head, 0).is_ok() => {
                let v = |k: usize| f64::from_le_bytes(std::array::from_fn(|i| head[k + i]));
                add(v(0), v(8));
            }
            // a handle that failed to move is spent
            _ if !open => blob = None,
            _ => {}
        }
    }
}

/// Plan bounds `[min, max]` of everything the model places, all storeys.
pub(crate) fn plan_bounds(model: &ddc_model::Model) -> Option<[[f64; 2]; 2]> {
    let [x, y] = plan_values(model);
    let span = |v: &[f64]| v.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &c| (a.min(c), b.max(c)));
    let ((x0, x1), (y0, y1)) = (span(&x), span(&y));
    (x0 <= x1 && y0 <= y1).then_some([[x0, y0], [x1, y1]])
}

/// Where most of the model is, on one axis: zero while half of it is near zero, else the median.
/// A stray object does not pull it, and it is never a point between two clusters.
fn typical(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    if v.iter().filter(|c| c.abs() <= NEAR).count() * 2 >= v.len() {
        return Some(0.0);
    }
    let mid = v.len() / 2;
    Some(*v.select_nth_unstable_by(mid, f64::total_cmp).1)
}

impl Editor {
    /// Moves the scene origin after the model, seldom: see [`SceneOrigin::follow`].
    pub(crate) fn follow_model(&mut self) {
        let [x, y] = plan_values(&self.model);
        if let (Some(x), Some(y)) = (typical(x), typical(y)) {
            self.plan_origin = self.plan_origin.follow([x, y]);
        }
    }

    /// Origin of this model's 3D scene: in height, the current level.
    pub fn scene_origin(&self) -> SceneOrigin {
        SceneOrigin { z: self.elevation, ..self.plan_origin }
    }

    /// Origin the 3D scene on screen was built at (its level may still be on the way).
    pub fn shown_origin(&self) -> SceneOrigin {
        self.scene_built()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64) -> SceneOrigin {
        SceneOrigin { x, y, z: 0.0 }
    }

    #[test]
    fn a_far_model_has_the_same_scene_positions_as_a_near_one() {
        let corners = [[0.0, 0.0, 0.0], [12.345, -0.015, 3.2], [-40.001, 25.0005, -1.5]];
        for d in [500_000.0, 5_000_000.0] {
            let o = at(d, -d).follow([d, -d]);
            for p in corners {
                let far = o.to_scene([p[0] + d, p[1] - d, p[2]]);
                let near = SceneOrigin::default().to_scene(p);
                assert!((far - near).length() < 1e-5, "{d}: {far} {near}");
                let back = o.to_world(far);
                assert!((back[0] - d - p[0]).abs() < 1e-5 && (back[1] + d - p[1]).abs() < 1e-5, "{back:?}");
            }
        }
    }

    #[test]
    fn the_origin_stays_at_zero_near_it_and_moves_seldom() {
        let zero = SceneOrigin::default();
        assert_eq!(zero.follow([7_999.0, -8_000.0]), zero);
        assert_eq!(zero.follow([f64::NAN, 1e9]), zero);
        let far = zero.follow([500_400.0, -300.0]);
        assert_eq!(far, at(500_000.0, 0.0));
        assert_eq!(far.key(), at(500_000.0, 0.0).key());
        assert_eq!(far.follow([509_000.0, 9_000.0]), far);
        assert_eq!(far.follow([510_600.0, 0.0]), at(511_000.0, 0.0));
        assert_eq!(far.follow([20.0, 20.0]), zero);
    }

    #[test]
    fn the_height_of_the_origin_is_the_current_level() {
        let mut ed = Editor::seeded(ddc_model::Model::open(":memory:").unwrap()).unwrap();
        ed.elevation = 6.0;
        assert_eq!(ed.scene_origin(), SceneOrigin { x: 0.0, y: 0.0, z: 6.0 });
        assert_eq!(ed.scene_origin().to_scene([1.0, 2.0, 9.0]), Vec3::new(1.0, 2.0, 3.0));
    }
}
